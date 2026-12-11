//! Extended notes: `docs/internals/planner/prepare.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::ir::Effort;
use crate::planner::{MAX_BRIEF_BYTES, visible};
use crate::review::PassBinding;
use crate::topology::events::RunnerKind;
use crate::util::terminal::TerminalLines;

const NO_DIRECTORY: &str = "upstroke plan creates no directory";
const KEPT: &str =
    "where runs and this machine's records are kept; upstroke plan writes no plan there";
const CONTAINER: &str = concat!(
    "this configuration runs its agents in a container; upstroke plan starts its agent ",
    "on the host, with the host's sign-in and not the container's",
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BriefSource {
    Text(String),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanOptions {
    pub brief: BriefSource,
    pub out: PathBuf,
    pub config: Option<PathBuf>,
    pub cwd: PathBuf,
    pub pools: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutTarget {
    dir: PathBuf,
    name: OsString,
}

impl OutTarget {
    pub fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
}

#[derive(Debug, Clone)]
pub struct Prepared {
    binding: PassBinding,
    effort: Effort,
    pool: Option<String>,
    prompt: String,
    brief_bytes: usize,
    out: OutTarget,
    warnings: Vec<String>,
}

impl Prepared {
    pub fn render_dry_run(&self) -> String {
        let mut lines = TerminalLines::default();
        for warning in &self.warnings {
            lines.push(format_args!("warning: {}", visible(warning)));
        }
        let agent = visible(&self.binding.agent);
        let model = visible(&self.binding.model);
        let effort = self.effort;
        let pool = match &self.pool {
            Some(name) => format!(", pool {}", visible(name)),
            None => String::new(),
        };
        lines.push(format_args!(
            "planner: would ask {agent} {model} at {effort} effort{pool}"
        ));
        let size = self.prompt.len();
        let brief = self.brief_bytes;
        lines.push(format_args!("prompt: {size} bytes (brief {brief} bytes)"));
        let path = shown(&self.out.path());
        lines.push(format_args!(
            "out: {path} does not exist; its directory does"
        ));
        lines.push(format_args!(
            "limit: 2 calls and one 30-minute budget for the probe and both calls"
        ));
        lines.push(format_args!("dry run: nothing was asked, written or spent"));
        lines.into_string()
    }
}

pub fn prepare(options: &PlanOptions) -> Result<Prepared, UpstrokeError> {
    let out = out_target(&options.out, &options.cwd)?;
    let brief = match &options.brief {
        BriefSource::Text(text) => read_brief(text.as_bytes())?,
        BriefSource::File(path) => {
            let file = std::fs::File::open(options.cwd.join(path)).map_err(unread)?;
            read_brief(file)?
        }
    };
    let mut warnings = Vec::new();
    let config = options.config.as_ref().map(|path| options.cwd.join(path));
    let pools = options.pools.as_ref().map(|path| options.cwd.join(path));
    let cfg = crate::config::load(
        config.as_deref(),
        &options.cwd,
        pools.as_deref(),
        &mut warnings,
    )
    .map_err(unloaded)?;
    if cfg.runner.kind == RunnerKind::Container {
        return Err(refused(CONTAINER));
    }
    let binding = crate::review::primary_binding(&cfg);
    let effort = cfg.review_effort();
    let pooled = crate::capacity::pool_for(&binding.agent, &cfg.pools);
    let pool = pooled.map(|found| found.name.clone());
    if crate::agent::adapter::by_id(&binding.agent).is_none() {
        let agent = visible(&binding.agent);
        let model = visible(&binding.model);
        let gives = format!("the configuration gives the reviewer {agent}/{model}");
        let said = format!("{gives}, and this build has no adapter for {agent}");
        return Err(refused(&said));
    }
    let prompt = crate::planner::request::prompt(&brief);
    Ok(Prepared {
        binding,
        effort,
        pool,
        prompt,
        brief_bytes: brief.len(),
        out,
        warnings,
    })
}

fn read_brief<R: Read>(reader: R) -> Result<String, UpstrokeError> {
    let mut bytes = Vec::new();
    let mut bounded = reader.take(MAX_BRIEF_BYTES as u64 + 1);
    bounded.read_to_end(&mut bytes).map_err(unread)?;
    if bytes.len() > MAX_BRIEF_BYTES {
        let said = format!("the brief is longer than {MAX_BRIEF_BYTES} bytes");
        return Err(refused(&said));
    }
    let Ok(brief) = String::from_utf8(bytes) else {
        return Err(refused("the brief is not UTF-8 text"));
    };
    if brief.trim().is_empty() {
        return Err(refused("the brief is empty"));
    }
    Ok(brief)
}

fn unread(error: std::io::Error) -> UpstrokeError {
    refused(&format!("the brief could not be read: {error}"))
}

fn unloaded(error: UpstrokeError) -> UpstrokeError {
    let said = error.to_string();
    let reason = said.strip_suffix('.').unwrap_or(&said);
    refused(&visible(reason))
}

pub fn out_target(out: &Path, cwd: &Path) -> Result<OutTarget, UpstrokeError> {
    let given = if out.is_absolute() {
        out.to_path_buf()
    } else {
        cwd.join(out)
    };
    let path = shown(&given);
    let named = given.file_name().zip(given.parent());
    let Some((name, parent)) = named.filter(|_| ends_in_a_name(out)) else {
        return Err(refused(&format!("--out {path} names no file")));
    };
    absent(&given, std::fs::symlink_metadata(&given))?;
    let dir = match std::fs::canonicalize(parent) {
        Ok(dir) if dir.is_dir() => dir,
        Ok(_) => return Err(unresolved(&path, parent, "it is not a directory")),
        Err(error) => return Err(unresolved(&path, parent, &error.to_string())),
    };
    let as_given = out.components().chain(given.components());
    let mut parts = as_given.chain(dir.components());
    if parts.any(|c| is_upstroke(c.as_os_str())) || is_upstroke(name) {
        let said = format!("--out {path} is under a .upstroke directory, {KEPT}");
        return Err(refused(&said));
    }
    Ok(OutTarget {
        dir,
        name: name.to_os_string(),
    })
}

fn ends_in_a_name(out: &Path) -> bool {
    let bytes = out.as_os_str().as_encoded_bytes();
    let mut parts = bytes.rsplit(|byte| std::path::is_separator(char::from(*byte)));
    !matches!(parts.next(), None | Some(b"" | b"." | b".."))
}

fn absent<T>(out: &Path, looked: std::io::Result<T>) -> Result<(), UpstrokeError> {
    let said = match looked {
        Ok(_) => "exists; upstroke plan never replaces a file".to_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => format!("could not be looked at: {error}"),
    };
    Err(refused(&format!("--out {} {said}", shown(out))))
}

fn unresolved(path: &str, parent: &Path, cause: &str) -> UpstrokeError {
    let dir = shown(parent);
    let said = format!("--out {path}: its directory {dir} could not be resolved");
    refused(&format!("{said}: {cause}; {NO_DIRECTORY}"))
}

fn is_upstroke(part: &OsStr) -> bool {
    part.as_encoded_bytes().eq_ignore_ascii_case(b".upstroke")
}

fn shown(path: &Path) -> String {
    let mut text = String::new();
    for chunk in path.as_os_str().as_encoded_bytes().utf8_chunks() {
        text.push_str(&visible(chunk.valid()));
        for byte in chunk.invalid() {
            text.push_str(&format!("<0x{byte:02X}>"));
        }
    }
    text
}

fn refused(said: &str) -> UpstrokeError {
    let message = format!("{said}. Nothing was asked or spent");
    UpstrokeError::Refused { message }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::workspace_manager::fixture::{create_dir, link_directory, scratch, write_file};

    const PINS: &str = concat!(
        "[[pins]]\ntier = \"frontier\"\nagent = \"codex\"\nmodel = \"gpt-6.2-astra\"\n\n",
        "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n\n",
    );
    const EFFORT: &str = "[routing.effort]\nreview = \"max\"\n";
    const DISABLED: &str = "[routing]\nreview = { enabled = false }\n\n";
    const POOLS: &str = "[pools.work]\nkind = \"subscription-window\"\nagent = \"codex\"\n";
    const OTHER_POOLS: &str =
        "[pools.other]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n";
    const RUNNER: &str = "[runner]\nkind = \"container\"\nimage = \"upstroke-dev:1\"\n";
    const UNDER: &str = concat!(
        "is under a .upstroke directory, where runs and this machine's records are kept; ",
        "upstroke plan writes no plan there. Nothing was asked or spent",
    );
    const IN_A_CONTAINER: &str = concat!(
        "this configuration runs its agents in a container; upstroke plan starts its agent ",
        "on the host, with the host's sign-in and not the container's. ",
        "Nothing was asked or spent",
    );
    const LONGER: &str = "the brief is longer than 65536 bytes. Nothing was asked or spent";
    const NOT_UTF8: &str = "the brief is not UTF-8 text. Nothing was asked or spent";
    const EMPTY: &str = "the brief is empty. Nothing was asked or spent";

    fn configured(root: &Path, config: &str, pools: &str) {
        write_file(&root.join("repo.toml"), config.as_bytes());
        write_file(&root.join("pools.toml"), pools.as_bytes());
    }

    fn usual(root: &Path) {
        configured(root, &format!("{PINS}{EFFORT}"), POOLS);
    }

    fn options(root: &Path, brief: BriefSource, out: PathBuf) -> PlanOptions {
        PlanOptions {
            brief,
            out,
            config: Some(root.join("repo.toml")),
            cwd: root.to_path_buf(),
            pools: Some(root.join("pools.toml")),
        }
    }

    fn text(brief: &str) -> BriefSource {
        BriefSource::Text(brief.to_owned())
    }

    fn spelt(path: &Path) -> String {
        visible(&path.display().to_string())
    }

    fn resolved(dir: &Path) -> PathBuf {
        std::fs::canonicalize(dir).expect("a scratch directory resolves")
    }

    fn existing(out: &Path) -> String {
        let path = shown(out);
        format!(
            "--out {path} exists; upstroke plan never replaces a file. Nothing was asked or spent"
        )
    }

    fn out_line(path: &Path) -> String {
        let path = shown(path);
        format!("out: {path} does not exist; its directory does")
    }

    fn refusal(options: &PlanOptions) -> String {
        let error = prepare(options).expect_err("the preparation refuses");
        format!("{error}")
    }

    fn rendered(options: &PlanOptions) -> String {
        let prepared = prepare(options).expect("the preparation succeeds");
        prepared.render_dry_run()
    }

    fn closing(render: &str) -> Vec<&str> {
        let lines: Vec<&str> = render.lines().collect();
        let (warnings, last) = lines.split_at(lines.len().saturating_sub(5));
        for warning in warnings {
            assert!(warning.starts_with("warning: "), "{render}");
        }
        last.to_vec()
    }

    fn beside_the_executable(tree: &Path, tail: &OsStr) -> PathBuf {
        let exe = std::env::current_exe().expect("the test executable has a path");
        let dir = exe.parent().expect("the test executable has a directory");
        let base = tree.file_name().expect("a scratch tree has a name");
        let mut name = base.to_os_string();
        name.push(tail);
        resolved(dir).join(name)
    }

    #[test]
    fn an_existing_out_is_refused_before_the_brief_is_read() {
        let tree = scratch("prepare-existing-out");
        let root = tree.path();
        usual(root);
        let file = root.join("plan.md");
        write_file(&file, b"a plan\n");
        let dir = root.join("plans");
        create_dir(&dir);
        let mut taken = vec![file, dir];
        if cfg!(unix) {
            let dangling = root.join("dangling.md");
            link_directory(&root.join("nowhere"), &dangling);
            taken.push(dangling);
        }
        let brief = BriefSource::File(root.join("no-brief.md"));
        for out in taken {
            let expected = existing(&out);
            assert_eq!(refusal(&options(root, brief.clone(), out)), expected);
        }
    }

    #[test]
    fn an_out_whose_directory_is_missing_is_refused() {
        let tree = scratch("prepare-missing-directory");
        let root = tree.path();
        usual(root);
        let missing = root.join("missing");
        let given = missing.join("plan.md");
        let out = shown(&given);
        let dir = shown(&missing);
        let begins = format!("--out {out}: its directory {dir} could not be resolved: ");
        let ends = "; upstroke plan creates no directory. Nothing was asked or spent";
        let said = refusal(&options(root, text("a brief"), given));
        assert!(said.starts_with(&begins), "{said}");
        assert!(said.ends_with(ends), "{said}");
        assert!(said.len() > begins.len() + ends.len(), "{said}");
    }

    #[test]
    fn an_out_that_cannot_be_looked_at_is_refused_and_not_taken_for_absent() {
        let tree = scratch("prepare-unlooked-out");
        let root = tree.path();
        usual(root);
        let out = root.join("plan.md");
        let path = shown(&out);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let cause = denied.to_string();
        let error = absent::<()>(&out, Err(denied)).expect_err("a denied look refuses");
        let looked = format!("--out {path} could not be looked at: ");
        let expected = format!("{looked}{cause}. Nothing was asked or spent");
        assert_eq!(format!("{error}"), expected);
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        absent::<()>(&out, Err(missing)).expect("a path that is not found is absent");
        let error = absent(&out, Ok(())).expect_err("a path that is found refuses");
        assert_eq!(format!("{error}"), existing(&out));
        if cfg!(unix) {
            let file = root.join("file.md");
            write_file(&file, b"a file\n");
            let under = file.join("plan.md");
            let looked = format!("--out {} could not be looked at: ", shown(&under));
            let said = refusal(&options(root, text("a brief"), under));
            assert!(said.starts_with(&looked), "{said}");
            assert!(said.ends_with(". Nothing was asked or spent"), "{said}");
        }
    }

    #[test]
    fn an_out_under_a_dot_upstroke_directory_is_refused_through_a_link_and_in_any_case() {
        let tree = scratch("prepare-kept-out");
        let root = tree.path();
        usual(root);
        let mut answers = root.to_path_buf();
        for part in [".upstroke", "state", "runs", "r", "answers"] {
            answers.push(part);
        }
        create_dir(&answers);
        let plain = root.join("plain");
        create_dir(&plain);
        let link = plain.join("answers");
        link_directory(&answers, &link);
        let other_tree = scratch("prepare-kept-out-cased");
        let other = other_tree.path();
        usual(other);
        let cased = other.join(".UPSTROKE");
        create_dir(&cased);
        let linked_tree = scratch("prepare-kept-out-named");
        let linked = linked_tree.path();
        usual(linked);
        let state = linked.join("state");
        create_dir(&state);
        let named = linked.join(".upstroke");
        link_directory(&state, &named);
        assert_eq!(resolved(&named), resolved(&state));
        let outs = [
            (root, answers.join("q.json")),
            (root, link.join("q.json")),
            (other, cased.join("q.json")),
            (linked, named.join("q.json")),
        ];
        for (cwd, out) in outs {
            let expected = format!("--out {} {UNDER}", shown(&out));
            assert_eq!(refusal(&options(cwd, text("a brief"), out)), expected);
        }
    }

    #[test]
    fn an_out_that_names_no_file_is_refused() {
        let tree = scratch("prepare-nameless-out");
        let root = tree.path();
        usual(root);
        let plans = root.join("plans");
        create_dir(&plans);
        let absent = root.join("missing").join("line\nfeed");
        let fed = shown(&absent);
        assert!(fed.ends_with("line<U+000A>feed"), "{fed}");
        let mut separators = vec![std::path::MAIN_SEPARATOR, '/'];
        separators.dedup();
        let mut outs = Vec::new();
        for separator in separators {
            for last in ["", ".", ".."] {
                for dir in [&plans, &absent] {
                    let mut spelling = dir.as_os_str().to_os_string();
                    spelling.push(format!("{separator}{last}"));
                    outs.push(PathBuf::from(spelling));
                }
            }
        }
        let brief = BriefSource::File(root.join("no-brief.md"));
        for out in outs {
            let path = shown(&out);
            let expected = format!("--out {path} names no file. Nothing was asked or spent");
            assert_eq!(refusal(&options(root, brief.clone(), out)), expected);
        }
    }

    #[test]
    fn a_container_configuration_is_refused() {
        let tree = scratch("prepare-container");
        let root = tree.path();
        configured(root, RUNNER, "");
        let given = options(root, text("a brief"), root.join("plan.md"));
        assert_eq!(refusal(&given), IN_A_CONTAINER);
    }

    #[test]
    fn an_absent_configuration_with_a_line_feed_in_its_name_is_refused_on_one_line() {
        let tree = scratch("prepare-unloaded-config");
        let root = tree.path();
        usual(root);
        let config = root.join("line\nfeed.toml");
        let path = spelt(&config);
        assert!(path.ends_with("line<U+000A>feed.toml"), "{path}");
        let given = PlanOptions {
            config: Some(config),
            ..options(root, text("a brief"), root.join("plan.md"))
        };
        let said = refusal(&given);
        assert!(!said.contains('\n'), "{said}");
        let ends = ". Nothing was asked or spent";
        let Some((_, reason)) = said.split_once(&format!("{path}: ")) else {
            panic!("{said}");
        };
        assert!(reason.ends_with(ends), "{said}");
        assert!(reason.len() > ends.len(), "{said}");
        if cfg!(unix) {
            let expected = format!("config error in {path}: file not found{ends}");
            assert_eq!(said, expected);
        }
    }

    #[test]
    fn a_brief_of_exactly_the_limit_is_read_and_one_byte_more_is_refused_from_a_file_and_from_the_argument()
     {
        let tree = scratch("prepare-brief-limit");
        let root = tree.path();
        usual(root);
        let out = root.join("plan.md");
        let limit = "a".repeat(MAX_BRIEF_BYTES);
        let over = "a".repeat(MAX_BRIEF_BYTES + 1);
        write_file(&root.join("limit.md"), limit.as_bytes());
        write_file(&root.join("over.md"), over.as_bytes());
        let at_limit = [
            BriefSource::File(root.join("limit.md")),
            BriefSource::Text(limit),
        ];
        for brief in at_limit {
            let given = options(root, brief, out.clone());
            let prepared = prepare(&given).expect("a brief of the limit is read");
            assert_eq!(prepared.brief_bytes, MAX_BRIEF_BYTES);
        }
        let over_limit = [
            BriefSource::File(root.join("over.md")),
            BriefSource::Text(over),
        ];
        for brief in over_limit {
            assert_eq!(refusal(&options(root, brief, out.clone())), LONGER);
        }
    }

    struct Counted {
        left: usize,
        handed: usize,
    }

    impl Read for Counted {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = buf.len().min(self.left);
            let (given, _) = buf.split_at_mut(count);
            given.fill(b'a');
            self.left -= count;
            self.handed += count;
            Ok(count)
        }
    }

    #[test]
    fn a_brief_is_read_through_one_bounded_read() {
        let mut reader = Counted {
            left: 100 * 1024,
            handed: 0,
        };
        let error = read_brief(&mut reader).expect_err("a brief of 100 KiB is refused");
        assert_eq!(format!("{error}"), LONGER);
        let handed = reader.handed;
        assert!(handed <= MAX_BRIEF_BYTES + 1, "{handed} bytes");
    }

    #[test]
    fn a_brief_that_is_not_utf8_or_is_only_whitespace_is_refused() {
        let tree = scratch("prepare-unusable-brief");
        let root = tree.path();
        usual(root);
        let out = root.join("plan.md");
        let bytes = root.join("bytes.md");
        write_file(&bytes, &[0xff, 0xfe, 0x61]);
        let blank = root.join("blank.md");
        write_file(&blank, b"  \t\n \t \n\n");
        for (brief, expected) in [(bytes, NOT_UTF8), (blank, EMPTY)] {
            let path = shown(&brief);
            let said = refusal(&options(root, BriefSource::File(brief), out.clone()));
            assert_eq!(said, expected);
            assert!(!said.contains(&path), "{said}");
        }
        let said = refusal(&options(root, text("  \t\n \t \n\n"), out));
        assert_eq!(said, EMPTY);
    }

    #[test]
    fn the_dry_run_names_the_review_plans_primary_binding_its_effort_and_its_pool() {
        let tree = scratch("prepare-dry-run");
        let root = tree.path();
        usual(root);
        let given = options(root, text("a brief"), root.join("plan.md"));
        let size = crate::planner::request::prompt("a brief").len();
        let mut expected = [
            "planner: would ask codex gpt-6.2-astra at max effort, pool work".to_owned(),
            format!("prompt: {size} bytes (brief 7 bytes)"),
            out_line(&resolved(root).join("plan.md")),
            "limit: 2 calls and one 30-minute budget for the probe and both calls".to_owned(),
            "dry run: nothing was asked, written or spent".to_owned(),
        ];
        assert_eq!(closing(&rendered(&given)), expected);
        configured(root, &format!("{PINS}{DISABLED}{EFFORT}"), POOLS);
        assert_eq!(closing(&rendered(&given)), expected);
        configured(root, &format!("{PINS}{EFFORT}"), OTHER_POOLS);
        expected[0] = "planner: would ask codex gpt-6.2-astra at max effort".to_owned();
        assert_eq!(closing(&rendered(&given)), expected);
    }

    #[test]
    fn the_dry_run_prints_a_path_with_a_space_whole_and_a_control_character_in_one_visibly() {
        let tree = scratch("prepare-shown-path");
        let root = tree.path();
        usual(root);
        let spaced = root.join("with space");
        create_dir(&spaced);
        let render = rendered(&options(root, text("a brief"), spaced.join("plan.md")));
        let whole = shown(&resolved(&spaced).join("plan.md"));
        let expected = format!("out: {whole} does not exist; its directory does");
        assert!(expected.contains("with space"), "{expected}");
        assert!(render.lines().any(|line| line == expected), "{render}");
        if cfg!(unix) {
            let fed = root.join("line\nfeed");
            create_dir(&fed);
            let other = rendered(&options(root, text("a brief"), fed.join("plan.md")));
            let expected = out_line(&resolved(&fed).join("plan.md"));
            assert!(expected.contains("line<U+000A>feed"), "{expected}");
            assert!(other.lines().any(|line| line == expected), "{other}");
            assert_eq!(other.matches('\n').count(), other.lines().count());
            assert_eq!(other.lines().count(), render.lines().count());
        }
    }

    #[test]
    fn a_relative_out_is_taken_from_the_working_directory() {
        let tree = scratch("prepare-relative-out");
        let root = tree.path();
        usual(root);
        let render = rendered(&options(root, text("a brief"), PathBuf::from("plan.md")));
        let expected = out_line(&resolved(root).join("plan.md"));
        assert!(render.lines().any(|line| line == expected), "{render}");
    }

    #[test]
    fn relative_brief_config_and_pools_names_are_taken_from_the_working_directory() {
        let tree = scratch("prepare-relative-inputs");
        let root = tree.path();
        let here = std::env::current_dir().expect("the test process has a working directory");
        assert_ne!(resolved(&here), resolved(root));
        usual(root);
        let brief = "a brief named relative to the working directory";
        write_file(&root.join("brief.md"), brief.as_bytes());
        let out = beside_the_executable(root, OsStr::new(".md"));
        let size = crate::planner::request::prompt(brief).len();
        let bytes = brief.len();
        let expected = [
            "planner: would ask codex gpt-6.2-astra at max effort, pool work".to_owned(),
            format!("prompt: {size} bytes (brief {bytes} bytes)"),
            out_line(&out),
            "limit: 2 calls and one 30-minute budget for the probe and both calls".to_owned(),
            "dry run: nothing was asked, written or spent".to_owned(),
        ];
        let given = PlanOptions {
            brief: BriefSource::File(PathBuf::from("brief.md")),
            out,
            config: Some(PathBuf::from("repo.toml")),
            cwd: root.to_path_buf(),
            pools: Some(PathBuf::from("pools.toml")),
        };
        assert_eq!(closing(&rendered(&given)), expected);
    }

    #[cfg(unix)]
    #[test]
    fn an_out_name_with_an_invalid_byte_prints_apart_from_one_with_the_replacement_character() {
        use std::os::unix::ffi::OsStrExt;
        let tree = scratch("prepare-two-names");
        let root = tree.path();
        usual(root);
        let byte = beside_the_executable(root, OsStr::from_bytes(b"-\xff.md"));
        let character = beside_the_executable(root, OsStr::new("-\u{FFFD}.md"));
        let mut told = Vec::new();
        for (out, mark) in [(byte, "-<0xFF>.md"), (character, "-\u{FFFD}.md")] {
            let path = shown(&out);
            assert!(path.ends_with(mark), "{path}");
            let looked = std::fs::symlink_metadata(&out);
            assert!(looked.is_err(), "{path} is taken");
            let expected = match absent(&out, looked) {
                Ok(()) => out_line(&out),
                Err(error) => format!("{error}"),
            };
            assert!(expected.contains(&format!("{path} ")), "{expected}");
            let said = match prepare(&options(root, text("a brief"), out)) {
                Ok(prepared) => prepared.render_dry_run(),
                Err(error) => format!("{error}"),
            };
            assert!(said.lines().any(|line| line == expected), "{said}");
            told.push(expected);
        }
        assert_ne!(told.first(), told.last());
    }
}
