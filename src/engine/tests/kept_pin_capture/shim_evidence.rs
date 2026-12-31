#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::shapes_and_children::ChildEngine;
#[cfg(unix)]
use super::*;

#[cfg(unix)]
pub(in super::super) struct GitShim {
    pub(in super::super) dir: PathBuf,
    pub(in super::super) log: PathBuf,
}

#[cfg(unix)]
pub(in super::super) struct ShimRule<'a> {
    pub(in super::super) subcommand: &'a str,
    pub(in super::super) holding: &'a str,
    pub(in super::super) after: bool,
    pub(in super::super) action: String,
}

#[cfg(unix)]
fn real_git() -> String {
    String::from_utf8(
        TestCommand::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .expect("find git")
            .stdout,
    )
    .expect("a UTF-8 path to git")
    .trim()
    .to_owned()
}

#[cfg(unix)]
pub(in super::super) fn git_shim(beside: &Path, label: &str, rules: &[ShimRule<'_>]) -> GitShim {
    let dir = beside.with_file_name(format!("{label}-shim"));
    fs_create_dir_all(&dir).expect("the shim's directory");
    let log = dir.join("calls.log");
    let real = real_git();
    let mut script = format!(
        "#!/bin/sh\nreal='{real}'\nforeign() {{ env -u GIT_INDEX_FILE -u GIT_NO_REPLACE_OBJECTS \"$real\" \"$@\"; }}\nsub=''\nskip=''\nfor a in \"$@\"; do\n  if [ -n \"$skip\" ]; then skip=''; continue; fi\n  case \"$a\" in\n    -C|-c) skip=1 ;;\n    -*) ;;\n    *) sub=\"$a\"; break ;;\n  esac\ndone\nprintf '%s\\n' \"$*\" >> '{}'\n",
        log.display()
    );
    let mut afters = String::new();
    for (index, rule) in rules.iter().enumerate() {
        let marker = dir.join(format!("rule-{index}.fired"));
        let guard = format!(
            "if [ \"$sub\" = '{}' ] && case \" $* \" in *'{}'*) true;; *) false;; esac && [ ! -e '{}' ]; then\n  : > '{}'\n{}\nfi\n",
            rule.subcommand,
            rule.holding,
            marker.display(),
            marker.display(),
            rule.action
        );
        if rule.after {
            afters.push_str(&guard);
        } else {
            script.push_str(&guard);
        }
    }
    if afters.is_empty() {
        script.push_str("exec \"$real\" \"$@\"\n");
    } else {
        script.push_str("\"$real\" \"$@\"\nstatus=$?\n");
        script.push_str(&afters);
        script.push_str("exit $status\n");
    }
    let shim = dir.join("git");
    // Written by a process of its own, never through a descriptor of this
    // test process: a fork another test thread makes while this process held
    // the shim open for writing keeps that writer until it execs, and the
    // child engine's exec of the shim then fails with ETXTBSY. The helper and
    // its witness are `runner::container::write_program_in_its_own_process`
    // and `the_reaper_relay_writer_leaves_no_writer_in_another_threads_fork`.
    crate::runner::container::write_program_in_its_own_process(&shim, &script);
    GitShim { dir, log }
}

#[cfg(unix)]
impl GitShim {
    pub(in super::super) fn path(&self) -> std::ffi::OsString {
        let mut path = self.dir.clone().into_os_string();
        path.push(":");
        path.push(crate::util::test_ambient::env_var_os("PATH").expect("a PATH"));
        path
    }

    pub(in super::super) fn fired(&self, rule: usize) -> bool {
        self.dir.join(format!("rule-{rule}.fired")).exists()
    }

    pub(in super::super) fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }
}

#[cfg(unix)]
pub(super) const EVIDENCE_HEAD: u16 = 2 * 1024;

#[cfg(unix)]
pub(super) const EVIDENCE_TAIL: u16 = 6 * 1024;

#[cfg(unix)]
pub(super) const EVIDENCE_TEXT: usize = 64 * 1024;

#[cfg(unix)]
#[track_caller]
pub(in super::super) fn assert_the_shim_fired(
    shim: &GitShim,
    child: &ChildEngine,
    report: &str,
    extra: &[PathBuf],
    what: std::fmt::Arguments<'_>,
) {
    assert!(
        shim.fired(0),
        "{what}{}",
        unfired_evidence(shim, child, report, extra)
    );
}

#[cfg(unix)]
pub(super) fn unfired_evidence(
    shim: &GitShim,
    child: &ChildEngine,
    report: &str,
    extra: &[PathBuf],
) -> String {
    let tree = shim.dir.parent();
    let marker = shim.dir.join("rule-0.fired");
    let script = shim.dir.join("git");
    let mut lines = vec![
        observed(tree, &marker, false),
        observed(tree, &shim.dir, false),
        observed_report(report),
    ];
    for path in [&shim.log, &child.log, &script].into_iter().chain(extra) {
        lines.push(observed(tree, path, true));
    }
    let mut text = String::from("\n  observed after exists() answered false, not by it:");
    for line in &lines {
        if !push_capped(&mut text, line) {
            break;
        }
    }
    text
}

#[cfg(unix)]
fn observed(tree: Option<&Path>, path: &Path, read: bool) -> String {
    let (Ok(text) | Err(text)) = observe(tree, path, read);
    said(format_args!("\n  {path:?}: {text}"))
}

#[cfg(unix)]
fn observe(tree: Option<&Path>, path: &Path, read: bool) -> Result<String, String> {
    let (dir, name) = evidence_parent(tree, path)?;
    evidence_at(&dir, &name, path, read)
}

#[cfg(unix)]
pub(super) fn evidence_parent(
    tree: Option<&Path>,
    path: &Path,
) -> Result<(fs::File, std::ffi::OsString), String> {
    let Some(tree) = tree else {
        return Err("not read: no fixture tree bounds it".to_owned());
    };
    let Ok(inside) = path.strip_prefix(tree) else {
        return Err("not read: outside the fixture's tree".to_owned());
    };
    let mut names = Vec::new();
    for part in inside.components() {
        let std::path::Component::Normal(name) = part else {
            return Err("not read: not a plain path in the tree".to_owned());
        };
        names.push(name);
    }
    let Some(leaf) = names.pop() else {
        return Err("not read: the fixture tree itself".to_owned());
    };
    let mut dir = open_directory_nofollow(tree).map_err(refused("the tree's open"))?;
    let mut at = tree.to_path_buf();
    for name in names {
        at.push(name);
        dir = match open_at(&dir, name, true) {
            Ok(next) => next,
            Err(error) => {
                let kind = error.kind();
                return Err(said(format_args!("not read: {at:?}: {kind:?}: {error}")));
            }
        };
    }
    Ok((dir, leaf.to_os_string()))
}

#[cfg(unix)]
pub(super) fn evidence_at(
    dir: &fs::File,
    name: &std::ffi::OsStr,
    path: &Path,
    read: bool,
) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let mut file = open_at(dir, name, false).map_err(refused("its open"))?;
    let opened = file.metadata().map_err(refused("its fstat"))?;
    let kind = kind_of(&opened);
    let len = opened.len();
    if !opened.is_file() {
        return Ok(said(format_args!("{kind}, not read")));
    }
    if !read {
        return Ok(said(format_args!("{kind} of {len} B, not read")));
    }
    let text = read_windows(&mut file, len)?;
    let after = file.metadata().map_err(refused("its second fstat"))?;
    let note = if changed(&opened, &after) {
        ", changed during the read"
    } else {
        ""
    };
    let later = match fs::symlink_metadata(path) {
        Ok(now) if (now.dev(), now.ino()) == (opened.dev(), opened.ino()) => String::new(),
        Ok(_) => "; a later lookup found another file".to_owned(),
        Err(error) => {
            let what = error.kind();
            said(format_args!("; a later lookup: {what:?}: {error}"))
        }
    };
    Ok(said(format_args!("{kind}{note}, {text}{later}")))
}

#[cfg(unix)]
fn read_windows(file: &mut fs::File, len: u64) -> Result<String, String> {
    let head = u64::from(EVIDENCE_HEAD);
    let tail = u64::from(EVIDENCE_TAIL);
    if len <= head + tail {
        let whole = read_window(file, 0, len)?;
        let mut text = said(format_args!("{len} B at its open: "));
        text.push_str(&shown(0, len, &whole));
        return Ok(text);
    }
    let from = len - tail;
    let first = read_window(file, 0, head)?;
    let last = read_window(file, from, tail)?;
    let mut text = said(format_args!("{len} B at its open, truncated: "));
    text.push_str(&shown(0, head, &first));
    text.push_str("; ");
    text.push_str(&shown(from, len, &last));
    Ok(text)
}

#[cfg(unix)]
pub(super) fn read_window(file: &mut fs::File, from: u64, want: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(size) = usize::try_from(want) else {
        return Err("not read: its window is too large".to_owned());
    };
    let start = SeekFrom::Start(from);
    file.seek(start).map_err(refused("its seek"))?;
    let mut bytes = vec![0; size];
    let mut filled = 0;
    while filled < size {
        let Some(spare) = bytes.get_mut(filled..) else {
            break;
        };
        match file.read(spare) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(refused("its read")(error)),
        }
    }
    bytes.truncate(filled);
    Ok(bytes)
}

#[cfg(unix)]
fn shown(from: u64, to: u64, bytes: &[u8]) -> String {
    let got = bytes.len();
    let mut text = said(format_args!("{from}..{to} requested, {got} B read: "));
    text.push_str(&said(format_args!("\"{}\"", bytes.escape_ascii())));
    text
}

#[cfg(unix)]
fn observed_report(report: &str) -> String {
    let bytes = report.as_bytes();
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let head = usize::from(EVIDENCE_HEAD);
    let tail = usize::from(EVIDENCE_TAIL);
    let text = if bytes.len() <= head + tail {
        shown(0, len, bytes)
    } else {
        let from = bytes.len() - tail;
        let first = bytes.get(..head).unwrap_or_default();
        let last = bytes.get(from..).unwrap_or_default();
        let mut text = shown(0, u64::from(EVIDENCE_HEAD), first);
        text.push_str("; ");
        text.push_str(&shown(len - u64::from(EVIDENCE_TAIL), len, last));
        text
    };
    said(format_args!("\n  the child's report, {len} B: {text}"))
}

#[cfg(unix)]
fn changed(before: &fs::Metadata, after: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    before.len() != after.len()
        || (before.mtime(), before.mtime_nsec()) != (after.mtime(), after.mtime_nsec())
        || (before.ctime(), before.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
}

#[cfg(unix)]
fn kind_of(meta: &fs::Metadata) -> &'static str {
    use std::os::unix::fs::FileTypeExt;
    let kind = meta.file_type();
    if kind.is_file() {
        "a regular file"
    } else if kind.is_dir() {
        "a directory"
    } else if kind.is_symlink() {
        "a symbolic link"
    } else if kind.is_fifo() {
        "a FIFO"
    } else if kind.is_socket() {
        "a socket"
    } else if kind.is_char_device() {
        "a character device"
    } else if kind.is_block_device() {
        "a block device"
    } else {
        "a file of another kind"
    }
}

#[cfg(unix)]
fn refused(what: &'static str) -> impl Fn(std::io::Error) -> String {
    move |error| {
        let kind = error.kind();
        said(format_args!("not read: {what}: {kind:?}: {error}"))
    }
}

#[cfg(unix)]
fn said(args: std::fmt::Arguments<'_>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    if text.write_fmt(args).is_err() {
        text.push_str("[a formatting error]");
    }
    text
}

#[cfg(unix)]
pub(super) fn push_capped(text: &mut String, line: &str) -> bool {
    let room = EVIDENCE_TEXT.saturating_sub(text.len());
    if line.len() <= room {
        text.push_str(line);
        return true;
    }
    let cap = EVIDENCE_TEXT;
    let mark = said(format_args!("\n  [the evidence stops at its cap, {cap} B]"));
    let mut end = cap.saturating_sub(mark.len());
    text.push_str(line);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(&mark);
    false
}
