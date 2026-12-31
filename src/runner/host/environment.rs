#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use crate::error::UpstrokeError;
use crate::runner::{AgentId, ExecutionRole};
use crate::workspace_manager::NO_REPLACEMENT_OBJECTS;

use super::{RESERVED_ALWAYS, credential_location, reserved_keys, supplies_credentials};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyCase {
    Sensitive,
    Insensitive,
}

impl KeyCase {
    pub const ALL: &'static [Self] = &[Self::Sensitive, Self::Insensitive];

    #[must_use]
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Insensitive
        } else {
            Self::Sensitive
        }
    }

    #[must_use]
    pub fn same_key(self, left: &OsStr, right: &OsStr) -> bool {
        match self {
            Self::Sensitive => left == right,
            Self::Insensitive => left.eq_ignore_ascii_case(right),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ObjectGraph {
    #[default]
    Recorded,
    RecordedIn(ManagedRepository),
    AsReplaced,
}

pub const CONFIG_PARAMETERS: &str = "GIT_CONFIG_PARAMETERS";

pub const RECORDED_OBJECTS_INCLUDE: &[u8] = b"[core]\n\tuseReplaceRefs = false\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitdirRule {
    Posix,
    Windows,
}

impl GitdirRule {
    pub const ALL: &'static [Self] = &[Self::Posix, Self::Windows];

    #[must_use]
    pub const fn native() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Posix
        }
    }

    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Posix | Self::Windows => "gitdir:",
        }
    }

    #[must_use]
    pub fn spelling(self, path: &[u8]) -> Vec<u8> {
        match self {
            Self::Posix => path.to_vec(),
            Self::Windows => {
                let local = match path.strip_prefix(br"\\?\UNC\") {
                    Some(share) => [b"//".as_slice(), share].concat(),
                    None => path.strip_prefix(br"\\?\").unwrap_or(path).to_vec(),
                };
                local
                    .into_iter()
                    .map(|byte| if byte == b'\\' { b'/' } else { byte })
                    .collect()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedRepository {
    common_dir: PathBuf,
    include: PathBuf,
    parameters: OsString,
}

impl ManagedRepository {
    pub fn new(common_dir: &Path, include: &Path, rule: GitdirRule) -> Result<Self, UpstrokeError> {
        Self::matching(common_dir, include, rule, folds_case)
    }

    fn matching(
        common_dir: &Path,
        include: &Path,
        rule: GitdirRule,
        mut folds: impl FnMut(&Path, &OsStr) -> Result<bool, String>,
    ) -> Result<Self, UpstrokeError> {
        let refuse = |why: &str| UpstrokeError::Refused {
            message: format!(
                "upstroke cannot keep role processes on the objects the repository at {} \
                 records without changing its configuration: {why}",
                common_dir.display()
            ),
        };
        if !common_dir.is_absolute() || !include.is_absolute() {
            return Err(refuse(&format!(
                "the repository's common directory and the include file {} must both be \
                 absolute paths",
                include.display()
            )));
        }
        let unicode = "a path is not valid Unicode, which Git for Windows cannot read from its \
                       environment";
        let (Some(common), Some(included)) = (path_bytes(common_dir), path_bytes(include)) else {
            return Err(refuse(unicode));
        };
        if rule.spelling(&common).contains(&b'\n') {
            return Err(refuse(
                "its path contains a newline, which Git cannot read in a configuration key",
            ));
        }
        let included = rule.spelling(&included);
        let unmeasured = |why: String| {
            refuse(&format!(
                "it could not look the directories on that path up in another case ({why}), \
                 so it cannot tell where Git must match the path with case and where without"
            ))
        };
        // A filesystem may find a name outside ASCII under spellings its bytes do not match:
        // another case, another Unicode normalisation. In such a name each run of bytes outside
        // ASCII, with the ASCII byte before it, as an accent may be a character of its own after
        // its letter, is `*[! -~]*`: text with a byte outside printable ASCII, which no neighbour
        // in printable ASCII and no empty name has. A run that may be all ASCII in another case,
        // as `ß` may be `SS`, is `?*`, or `[!.]*` where it starts the name, so it is never `.` or
        // `..`. A dot, wherever it stands, stays out of any run, so the pattern still asks for
        // it. The cost: a repository whose path differs from this one only in names that fit
        // the same pattern is matched as well.
        let written = |into: &mut Vec<u8>, spelled: &[u8], folded: bool| {
            let name = spelled.strip_prefix(b".").unwrap_or(spelled);
            into.extend((name.len() < spelled.len()).then_some(b'.'));
            let start = into.len();
            for part in name.chunk_by(|byte, next| byte.is_ascii() || !next.is_ascii()) {
                let ascii = part.iter().take_while(|byte| byte.is_ascii()).count();
                let before = part.iter().take(ascii).next_back();
                let joins = ascii < part.len() && before.is_some_and(|byte| *byte != b'.');
                let kept = ascii - usize::from(joins);
                let (kept, run) = part.split_at_checked(kept).unwrap_or((part, b""));
                matched(into, kept, folded);
                let run = String::from_utf8_lossy(run);
                into.extend_from_slice(if run.is_empty() {
                    b""
                } else if !run.to_lowercase().to_uppercase().is_ascii() {
                    b"*[! -~]*"
                } else if into.len() == start {
                    b"[!.]*"
                } else {
                    b"?*"
                });
            }
        };
        let mut common = Vec::new();
        let mut parent = PathBuf::new();
        for component in common_dir.components() {
            let Some(bytes) = path_bytes(Path::new(component.as_os_str())) else {
                return Err(refuse(unicode));
            };
            match component {
                // A share's server and share name are judged each by itself, and a share name
                // ignores case: what is kept of one outside ASCII carries both cases.
                Component::Prefix(_) => {
                    let spelled = rule.spelling(&bytes);
                    for (at, name) in spelled.split(|byte| *byte == b'/').enumerate() {
                        if at > 0 {
                            common.push(b'/');
                        }
                        written(&mut common, name, !name.is_ascii());
                    }
                }
                Component::RootDir => common.push(b'/'),
                Component::Normal(name) => {
                    let folded = folds(&parent, name).map_err(unmeasured)?;
                    if common.last().is_some_and(|last| *last != b'/') {
                        common.push(b'/');
                    }
                    written(&mut common, &rule.spelling(&bytes), folded);
                }
                Component::CurDir | Component::ParentDir => {
                    return Err(refuse(
                        "its path holds a `.` or `..` component, which the path Git matches \
                         never does",
                    ));
                }
            }
            parent.push(component);
        }
        let mut linked = b"/".to_vec();
        let folded = folds(common_dir, OsStr::new("refs")).map_err(unmeasured)?;
        matched(&mut linked, b"worktrees", folded);
        linked.extend_from_slice(b"/*");
        let mut parameters = Vec::new();
        for suffix in [b"".as_slice(), linked.as_slice()] {
            if !parameters.is_empty() {
                parameters.push(b' ');
            }
            let key = [
                b"includeIf.".as_slice(),
                rule.keyword().as_bytes(),
                &common,
                suffix,
                b".path",
            ]
            .concat();
            parameters.extend(single_quoted(&key));
            parameters.push(b'=');
            parameters.extend(single_quoted(&included));
        }
        let Some(parameters) = os_string(parameters) else {
            return Err(refuse("the include entries are not valid Unicode"));
        };
        Ok(Self {
            common_dir: common_dir.to_path_buf(),
            include: include.to_path_buf(),
            parameters,
        })
    }

    #[must_use]
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    #[must_use]
    pub fn include(&self) -> &Path {
        &self.include
    }

    #[must_use]
    pub fn parameters(&self) -> &OsStr {
        &self.parameters
    }

    pub fn verify_include(&self) -> Result<(), UpstrokeError> {
        match std::fs::read(&self.include) {
            Ok(bytes) if bytes == RECORDED_OBJECTS_INCLUDE => Ok(()),
            Ok(_) => Err(self.include_refusal("it no longer holds what upstroke wrote there")),
            Err(error) => Err(self.include_refusal(&error.to_string())),
        }
    }

    fn include_refusal(&self, why: &str) -> UpstrokeError {
        UpstrokeError::Refused {
            message: format!(
                "refusing to start a role process: the include file {} that keeps Git \
                 commands in the repository at {} on the objects it records cannot be \
                 used ({why}), and without it they would read what `git replace` \
                 substitutes for them. Resuming the run writes it again",
                self.include.display(),
                self.common_dir.display()
            ),
        }
    }
}

fn folds_case(parent: &Path, name: &OsStr) -> Result<bool, String> {
    match in_the_other_case(name) {
        Some(other) => same_entry(&parent.join(name), &parent.join(other)),
        None => Ok(false),
    }
}

fn in_the_other_case(name: &OsStr) -> Option<OsString> {
    let bytes = path_bytes(Path::new(name))?;
    if !bytes.iter().any(u8::is_ascii_alphabetic) {
        return None;
    }
    os_string(bytes.iter().map(|byte| other_case(*byte)).collect())
}

const fn other_case(byte: u8) -> u8 {
    if byte.is_ascii_lowercase() {
        byte.to_ascii_uppercase()
    } else {
        byte.to_ascii_lowercase()
    }
}

#[cfg(unix)]
fn same_entry(entry: &Path, other: &Path) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    let found = std::fs::symlink_metadata(entry).map_err(|error| failed(entry, error))?;
    match std::fs::symlink_metadata(other) {
        Ok(other) => Ok(other.dev() == found.dev() && other.ino() == found.ino()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed(other, error)),
    }
}

#[cfg(not(unix))]
fn same_entry(entry: &Path, other: &Path) -> Result<bool, String> {
    let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    let found = std::fs::canonicalize(entry).map_err(|error| failed(entry, error))?;
    match std::fs::canonicalize(other) {
        Ok(other) => Ok(other == found),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed(other, error)),
    }
}

fn matched(into: &mut Vec<u8>, spelled: &[u8], folded: bool) {
    for byte in spelled {
        if folded && byte.is_ascii_alphabetic() {
            into.extend_from_slice(&[b'[', *byte, other_case(*byte), b']']);
            continue;
        }
        if matches!(byte, b'\\' | b'*' | b'?' | b'[' | b']') {
            into.push(b'\\');
        }
        into.push(*byte);
    }
}

fn single_quoted(text: &[u8]) -> Vec<u8> {
    let mut quoted = vec![b'\''];
    for byte in text {
        if *byte == b'\'' {
            quoted.extend_from_slice(br"'\''");
        } else {
            quoted.push(*byte);
        }
    }
    quoted.push(b'\'');
    quoted
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Some(path.as_os_str().as_bytes().to_vec())
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Option<Vec<u8>> {
    path.to_str().map(|path| path.as_bytes().to_vec())
}

#[cfg(unix)]
fn os_string(bytes: Vec<u8>) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Some(OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn os_string(bytes: Vec<u8>) -> Option<OsString> {
    String::from_utf8(bytes).ok().map(OsString::from)
}

pub struct HostEnvironment {
    base: Vec<(OsString, OsString)>,
    case: KeyCase,
    objects: ObjectGraph,
}

impl HostEnvironment {
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            base: crate::util::host_process_environment(),
            case: KeyCase::current(),
            objects: ObjectGraph::Recorded,
        }
    }

    #[must_use]
    pub fn with_base(base: Vec<(OsString, OsString)>, case: KeyCase) -> Self {
        Self {
            base,
            case,
            objects: ObjectGraph::Recorded,
        }
    }

    #[must_use]
    pub fn reading(mut self, objects: ObjectGraph) -> Self {
        self.objects = objects;
        self
    }

    #[must_use]
    pub const fn objects(&self) -> &ObjectGraph {
        &self.objects
    }

    #[must_use]
    pub fn base(&self) -> &[(OsString, OsString)] {
        &self.base
    }

    #[must_use]
    pub const fn case(&self) -> KeyCase {
        self.case
    }

    #[must_use]
    pub fn reserved_values(
        &self,
        role: &ExecutionRole,
        agent: Option<&AgentId>,
        profile: Option<&Path>,
    ) -> Vec<(&'static str, OsString)> {
        let mut supplied = Vec::new();
        for key in RESERVED_ALWAYS {
            if let Some(value) = self.lookup(key) {
                supplied.push((*key, value));
            }
        }
        if supplies_credentials(role) {
            if let Some(key) = agent.and_then(credential_location) {
                let value = profile
                    .map(|profile| profile.as_os_str().to_os_string())
                    .or_else(|| self.lookup(key));
                if let Some(value) = value {
                    supplied.push((key, value));
                }
            }
        }
        supplied
    }

    pub fn compose(
        &self,
        role: &ExecutionRole,
        agent: Option<&AgentId>,
        profile: Option<&Path>,
        overlay: &[(String, String)],
    ) -> Result<Vec<(OsString, OsString)>, UpstrokeError> {
        self.preflight(overlay)?;
        let mut composed = self.base.clone();
        for reserved in reserved_keys() {
            composed.retain(|(name, _)| !self.case.same_key(name, OsStr::new(reserved)));
        }
        for (key, value) in self.reserved_values(role, agent, profile) {
            upsert(&mut composed, self.case, OsString::from(key), value);
        }
        for (key, value) in overlay {
            upsert(
                &mut composed,
                self.case,
                OsString::from(key),
                OsString::from(value),
            );
        }
        match &self.objects {
            ObjectGraph::Recorded => {
                let (key, value) = NO_REPLACEMENT_OBJECTS;
                upsert(
                    &mut composed,
                    self.case,
                    OsString::from(key),
                    OsString::from(value),
                );
            }
            ObjectGraph::RecordedIn(repository) => {
                // The last entry of the name, which is the one a child would have received.
                let mut parameters = composed
                    .iter()
                    .rfind(|(name, _)| self.case.same_key(name, OsStr::new(CONFIG_PARAMETERS)))
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default();
                if !parameters.is_empty() {
                    parameters.push(" ");
                }
                parameters.push(repository.parameters());
                upsert(
                    &mut composed,
                    self.case,
                    OsString::from(CONFIG_PARAMETERS),
                    parameters,
                );
            }
            ObjectGraph::AsReplaced => {}
        }
        Ok(composed)
    }

    pub fn preflight(&self, overlay: &[(String, String)]) -> Result<(), UpstrokeError> {
        for (key, _) in overlay {
            if let Some(reserved) = reserved_keys()
                .into_iter()
                .find(|reserved| self.case.same_key(OsStr::new(key), OsStr::new(reserved)))
            {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the command overlay sets `{key}`, which is reserved by the host runner \
                         (`{reserved}`). An adapter may select a profile or change CLI behaviour, \
                         but the runner owns the environment the process executes in \
                         (DESIGN.md:258-264)"
                    ),
                });
            }
        }
        Ok(())
    }

    pub(super) fn lookup(&self, key: &str) -> Option<OsString> {
        self.base
            .iter()
            .find(|(name, _)| self.case.same_key(name, OsStr::new(key)))
            .map(|(_, value)| value.clone())
    }
}

/// Leaves one entry of `key`, holding `value`, in the place and spelling of the first one, and
/// removes the others: a child receives the last entry of a name, so a later one would win.
fn upsert(into: &mut Vec<(OsString, OsString)>, case: KeyCase, key: OsString, value: OsString) {
    let mut value = Some(value);
    into.retain_mut(|(name, held)| {
        if !case.same_key(name, &key) {
            return true;
        }
        match value.take() {
            Some(value) => {
                *held = value;
                true
            }
            None => false,
        }
    });
    if let Some(value) = value {
        into.push((key, value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKTREES_FOLDED: &str = "[wW][oO][rR][kK][tT][rR][eE][eE][sS]";

    fn entries(pattern: &str, worktrees: &str, include: &str) -> OsString {
        OsString::from(format!(
            "'includeIf.{pattern}.path'='{include}' \
             'includeIf.{pattern}/{worktrees}/*.path'='{include}'"
        ))
    }

    #[cfg(unix)]
    #[test]
    fn each_component_is_matched_with_case_unless_its_directory_folds_it() {
        let common = Path::new(r"/srv/it's [x]*?\y/.git");
        let include = Path::new("/home/u/.upstroke/git/recorded-objects.gitconfig");
        let exact = r"gitdir:/srv/it'\''s \[x\]\*\?\\y/.git";
        for (folding, pattern, worktrees) in [
            (&[][..], exact, "worktrees"),
            (
                &[r"it's [x]*?\y"][..],
                r"gitdir:/srv/[iI][tT]'\''[sS] \[[xX]\]\*\?\\[yY]/.git",
                "worktrees",
            ),
            (
                &["srv", r"it's [x]*?\y", ".git", "refs"][..],
                r"gitdir:/[sS][rR][vV]/[iI][tT]'\''[sS] \[[xX]\]\*\?\\[yY]/.[gG][iI][tT]",
                WORKTREES_FOLDED,
            ),
            (&["refs"][..], exact, WORKTREES_FOLDED),
            (
                &[".git"][..],
                r"gitdir:/srv/it'\''s \[x\]\*\?\\y/.[gG][iI][tT]",
                "worktrees",
            ),
        ] {
            let mut asked = Vec::new();
            let repository =
                ManagedRepository::matching(common, include, GitdirRule::Posix, |parent, name| {
                    asked.push(parent.join(name));
                    Ok(folding.iter().any(|folds| OsStr::new(folds) == name))
                })
                .expect("a path Git can read in a key");
            assert_eq!(
                repository.parameters(),
                entries(pattern, worktrees, &include.display().to_string()),
                "folding {folding:?}: a component its directory folds carries both cases of \
                 each ASCII letter, every other byte is escaped as it was, the keyword is \
                 `gitdir:` whatever folds, and `worktrees` folds where the common directory \
                 finds `refs` in another case, whatever the component `.git` does"
            );
            assert_eq!(
                asked,
                [
                    "/srv",
                    r"/srv/it's [x]*?\y",
                    r"/srv/it's [x]*?\y/.git",
                    r"/srv/it's [x]*?\y/.git/refs",
                ]
                .map(PathBuf::from),
                "each component is looked up in the directory that holds it, from the root, \
                 and then `refs` in the common directory, which holds `worktrees`"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_rule_matches_its_prefix_as_spelled_and_each_component_by_its_directory() {
        let include = Path::new(r"C:\Users\Me\.upstroke\git\recorded-objects.gitconfig");
        for (common, folding, pattern, worktrees) in [
            (
                r"\\?\C:\Users\Me\it's [x]\.git",
                &[][..],
                r"gitdir:C:/Users/Me/it'\''s \[x\]/.git",
                "worktrees",
            ),
            (
                r"\\?\C:\Users\Me\it's [x]\.git",
                &["Users", "Me"][..],
                r"gitdir:C:/[Uu][sS][eE][rR][sS]/[Mm][eE]/it'\''s \[x\]/.git",
                "worktrees",
            ),
            (
                r"\\?\UNC\server\share\repo\.git",
                &["repo", ".git", "refs"][..],
                r"gitdir://server/share/[rR][eE][pP][oO]/.[gG][iI][tT]",
                WORKTREES_FOLDED,
            ),
        ] {
            let repository = ManagedRepository::matching(
                Path::new(common),
                include,
                GitdirRule::Windows,
                |_, name| Ok(folding.iter().any(|folds| OsStr::new(folds) == name)),
            )
            .expect("a path Git can read in a key");
            assert_eq!(
                repository.parameters(),
                entries(
                    pattern,
                    worktrees,
                    "C:/Users/Me/.upstroke/git/recorded-objects.gitconfig"
                ),
                "{common}, folding {folding:?}"
            );
        }
    }

    #[test]
    fn a_path_whose_directories_cannot_be_looked_up_in_another_case_is_refused() {
        let root = std::env::temp_dir();
        let include = root.join("recorded-objects.gitconfig");
        let refused = ManagedRepository::matching(
            &root.join("repo").join(".git"),
            &include,
            GitdirRule::native(),
            |parent, name| Err(format!("{} is gone", parent.join(name).display())),
        )
        .expect_err("a condition whose case nobody measured is never written")
        .to_string();
        assert!(
            refused.contains("could not look the directories on that path up in another case")
                && refused.contains(" is gone"),
            "{refused}"
        );
        let refused = ManagedRepository::matching(
            &root.join("repo").join(".git"),
            &include,
            GitdirRule::native(),
            |parent, name| {
                if name == "refs" {
                    Err(format!("{} is gone", parent.join(name).display()))
                } else {
                    Ok(false)
                }
            },
        )
        .expect_err("a `worktrees` whose directory nobody measured is never written")
        .to_string();
        assert!(
            refused.contains("could not look the directories on that path up in another case")
                && refused.contains("refs is gone"),
            "{refused}"
        );
        let refused = ManagedRepository::matching(
            &root.join("..").join("repo").join(".git"),
            &include,
            GitdirRule::native(),
            |_, _| Ok(false),
        )
        .expect_err("Git matches a path with no `..` in it")
        .to_string();
        assert!(refused.contains("`..`"), "{refused}");
    }

    #[test]
    fn a_component_outside_ascii_is_matched_by_its_kept_characters_and_a_wildcard() {
        let (root, spelled) = if cfg!(windows) {
            (r"C:\", "C:/")
        } else {
            ("/", "/")
        };
        let path = |names: &[&OsStr]| {
            names
                .iter()
                .fold(PathBuf::from(root), |path, name| path.join(name))
        };
        let include = path(&["qxz-star", "include"].map(OsStr::new));
        let included = format!("{spelled}qxz-star/include");
        let accented = path(&["qxz-star", "caf\u{e9}", "repo", ".git"].map(OsStr::new));
        // The bytes `caf` and 0xe9, which are no UTF-8.
        #[cfg(unix)]
        let not_utf8 = [(
            <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"caf\xe9").to_os_string(),
            false,
            "ca*[! -~]*",
        )];
        #[cfg(not(unix))]
        let not_utf8: [(OsString, bool, &str); 0] = [];
        let rows = [
            ("caf\u{e9}", false, "ca*[! -~]*"),
            ("caf\u{e9}", true, "[cC][aA]*[! -~]*"),
            ("cafe\u{301}", false, "caf*[! -~]*"),
            ("\u{fc}ber", false, "*[! -~]*ber"),
            (
                "\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}",
                false,
                "*[! -~]*",
            ),
            (".x\u{e9}", false, ".*[! -~]*"),
            (".\u{e9}", false, ".*[! -~]*"),
            ("..\u{e9}", false, "..*[! -~]*"),
            ("a.\u{e9}", false, "a.*[! -~]*"),
            ("\u{e9}a\u{e9}", false, "*[! -~]**[! -~]*"),
            ("[\u{e9}]", false, r"*[! -~]*\]"),
            ("stra\u{df}e", false, "str?*e"),
            ("stra\u{df}e", true, "[sS][tT][rR]?*[eE]"),
            ("\u{df}", false, "[!.]*"),
            (".\u{df}", false, ".[!.]*"),
            ("..\u{df}", false, "..?*"),
            ("...\u{df}", false, "...?*"),
            ("a\u{df}", false, "[!.]*"),
            (".a\u{df}", false, ".[!.]*"),
            ("..a\u{df}", false, "..?*"),
            ("\u{e9}.\u{df}", false, "*[! -~]*.?*"),
            ("\u{e9}\u{df}", false, "*[! -~]*"),
        ]
        .map(|(name, folds, pattern)| (OsString::from(name), folds, pattern));
        for (name, folding, pattern) in rows.into_iter().chain(not_utf8) {
            let common = path(&[
                OsStr::new("qxz-star"),
                &name,
                OsStr::new("repo"),
                OsStr::new(".git"),
            ]);
            let mut asked = Vec::new();
            let scope = ManagedRepository::matching(
                &common,
                &include,
                GitdirRule::native(),
                |parent, component| {
                    asked.push(parent.join(component));
                    Ok(folding && component == name.as_os_str())
                },
            )
            .expect("a fixed absolute path Git can read in a key");
            assert_eq!(
                scope.parameters(),
                entries(
                    &format!("gitdir:{spelled}qxz-star/{pattern}/repo/.git"),
                    "worktrees",
                    &included
                ),
                "{}, its directory folding: {folding}: each run of bytes outside ASCII, with \
                 the ASCII byte before it unless that is a dot, is a wildcard that asks for a byte \
                 outside printable ASCII, or for any text where its letters may all be ASCII in \
                 another case, \
                 every other byte is written as before, and the ASCII letters a folding \
                 directory keeps carry both cases",
                common.display()
            );
            let mut looked_up: Vec<PathBuf> = common
                .ancestors()
                .filter(|ancestor| ancestor.parent().is_some())
                .map(Path::to_path_buf)
                .collect();
            looked_up.reverse();
            looked_up.push(common.join("refs"));
            assert_eq!(
                asked,
                looked_up,
                "{}: each component is looked up in the directory that holds it, one outside \
                 ASCII too, and then `refs` in the common directory",
                common.display()
            );
        }
        let refused = ManagedRepository::matching(
            &accented,
            &include,
            GitdirRule::native(),
            |parent, name| {
                if name == "caf\u{e9}" {
                    Err(format!("{} is gone", parent.join(name).display()))
                } else {
                    Ok(false)
                }
            },
        )
        .expect_err("a component outside ASCII whose case nobody measured is never written")
        .to_string();
        assert!(
            refused.contains("could not look the directories on that path up in another case")
                && refused.contains("caf\u{e9} is gone"),
            "{refused}"
        );
        if cfg!(windows) {
            let share = format!(r"\\?\UNC\server\{}\repo\.git", "caf\u{e9}");
            let scope = ManagedRepository::matching(
                Path::new(&share),
                &include,
                GitdirRule::Windows,
                |_, _| Ok(false),
            )
            .expect("a share Git can read in a key");
            assert_eq!(
                scope.parameters(),
                entries(
                    "gitdir://server/[cC][aA]*[! -~]*/repo/.git",
                    "worktrees",
                    &included
                ),
                "{share}: the server and the share name are judged each by itself, and the \
                 letters kept of a share name outside ASCII carry both cases"
            );
        }
    }

    #[test]
    fn a_name_the_base_repeats_leaves_the_runners_entries_last() {
        let (common, include) = if cfg!(windows) {
            (r"C:\qxz-repeated\.git", r"C:\qxz-repeated\include")
        } else {
            ("/qxz-repeated/.git", "/qxz-repeated/include")
        };
        let scope = ManagedRepository::matching(
            Path::new(common),
            Path::new(include),
            GitdirRule::native(),
            |_, _| Ok(false),
        )
        .expect("a fixed absolute path Git can read in a key");
        let ours = scope.parameters().to_string_lossy().into_owned();
        let made_up = "QXZ_REPEATED_NAME";
        let kept = "QXZ_KEPT_TWICE";
        for case in KeyCase::ALL {
            for (name, objects, overlay, expected) in [
                (
                    CONFIG_PARAMETERS,
                    ObjectGraph::RecordedIn(scope.clone()),
                    None,
                    format!("'core.useReplaceRefs'='true' {ours}"),
                ),
                (
                    CONFIG_PARAMETERS,
                    ObjectGraph::RecordedIn(scope.clone()),
                    Some("'color.ui'='auto'"),
                    format!("'color.ui'='auto' {ours}"),
                ),
                (
                    NO_REPLACEMENT_OBJECTS.0,
                    ObjectGraph::Recorded,
                    None,
                    NO_REPLACEMENT_OBJECTS.1.to_owned(),
                ),
                (
                    made_up,
                    ObjectGraph::Recorded,
                    Some("overlaid"),
                    "overlaid".to_owned(),
                ),
            ] {
                let (first, second) = if name == CONFIG_PARAMETERS {
                    ("'color.ui'='false'", "'core.useReplaceRefs'='true'")
                } else {
                    ("0", "the-operators-own")
                };
                let spelled = match case {
                    KeyCase::Sensitive => name.to_owned(),
                    KeyCase::Insensitive => name.to_ascii_lowercase(),
                };
                let base = [
                    (kept, "kept-first"),
                    (spelled.as_str(), first),
                    (kept, "kept-second"),
                    (name, second),
                ]
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .to_vec();
                let overlay: Vec<(String, String)> = overlay
                    .map(|value| vec![(name.to_owned(), value.to_owned())])
                    .unwrap_or_default();
                let composed = HostEnvironment::with_base(base, *case)
                    .reading(objects)
                    .compose(&ExecutionRole::Gate, None, None, &overlay)
                    .expect("compose");
                let held = |name: &str| -> Vec<(usize, String, String)> {
                    composed
                        .iter()
                        .enumerate()
                        .filter(|(_, (held, _))| case.same_key(held, OsStr::new(name)))
                        .map(|(at, (held, value))| {
                            (
                                at,
                                held.to_string_lossy().into_owned(),
                                value.to_string_lossy().into_owned(),
                            )
                        })
                        .collect()
                };
                assert_eq!(
                    held(name),
                    [(1, spelled.clone(), expected)],
                    "{case:?}, {name}, overlay {overlay:?}: a base that holds the name twice \
                     leaves one entry, where the first was and spelled as it was, holding what \
                     the runner and the overlay set, because a child receives the last entry \
                     of a name"
                );
                assert_eq!(
                    held(kept),
                    [
                        (0, kept.to_owned(), "kept-first".to_owned()),
                        (2, kept.to_owned(), "kept-second".to_owned()),
                    ],
                    "{case:?}, {name}: a name nobody sets keeps its entries as they are"
                );
            }
        }
    }

    #[test]
    fn a_name_that_is_not_valid_unicode_is_not_the_name_it_is_shown_as() {
        #[cfg(unix)]
        let raw = <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"X\xff").to_os_string();
        #[cfg(windows)]
        let raw = <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0x58, 0xd800]);
        let shown = raw.to_string_lossy().into_owned();
        assert_eq!(shown, "X\u{fffd}", "both names are shown alike");
        let base = vec![
            (OsString::from(&shown), OsString::from("first")),
            (raw.clone(), OsString::from("second")),
        ];
        let overlay = [(shown.to_ascii_lowercase(), "overlaid".to_owned())];
        let held: Vec<(OsString, OsString)> =
            HostEnvironment::with_base(base, KeyCase::Insensitive)
                .compose(&ExecutionRole::Gate, None, None, &overlay)
                .expect("compose")
                .into_iter()
                .filter(|(name, _)| name.to_string_lossy() == shown)
                .collect();
        assert_eq!(
            held,
            [
                (OsString::from(&shown), OsString::from("overlaid")),
                (raw, OsString::from("second")),
            ],
            "setting a name in either case leaves an entry of another name where it was, one that \
             is not valid Unicode and only shown alike too"
        );
    }

    #[test]
    fn runner_debug_counts_inherited_entries_without_names_or_values() {
        let inherited = [
            ("QXZ_SYNTHETIC_NAME_ONE", "qxz-synthetic-value-one"),
            ("QXZ_SYNTHETIC_NAME_TWO", "qxz-synthetic-value-two"),
            ("QXZ_SYNTHETIC_NAME_THREE", "qxz-synthetic-value-three"),
        ];
        let marker = "qxz-synthetic-repository";
        let cached = "qxz-synthetic-cached-path";
        let (common, include) = if cfg!(windows) {
            (
                r"C:\qxz-synthetic-repository\.git",
                r"C:\qxz-synthetic-repository\include",
            )
        } else {
            (
                "/qxz-synthetic-repository/.git",
                "/qxz-synthetic-repository/include",
            )
        };
        let repository = ManagedRepository::matching(
            Path::new(common),
            Path::new(include),
            GitdirRule::native(),
            |_, _| Ok(false),
        )
        .expect("a fixed absolute path Git can read in a key");
        for count in [0, inherited.len()] {
            let base: Vec<(OsString, OsString)> = inherited[..count]
                .iter()
                .map(|&(name, value)| (name.into(), value.into()))
                .collect();
            let environment = HostEnvironment::with_base(base, KeyCase::Sensitive)
                .reading(ObjectGraph::RecordedIn(repository.clone()));
            let runner = super::super::HostRunner::new().with_environment(environment);
            let composed = [(OsString::from("PATH"), OsString::from(cached))];
            let _ = runner.program_for("./qxz-synthetic-probe", &composed);
            let compact = format!("{runner:?}");
            let pretty = format!("{runner:#?}");
            let policy = runner.policy();
            let digest = runner.policy_digest();
            let compact_is_exact = compact
                == format!(
                    "HostRunner {{ policy: {policy:?}, digest: {digest:?}, \
                     inherited_entries: {count}, .. }}"
                );
            if count == 0 {
                assert!(
                    compact_is_exact,
                    "the compact form of a runner with 0 inherited entries is not exactly its \
                     policy, digest and count"
                );
            } else {
                assert!(
                    compact_is_exact,
                    "the compact form of a runner with 3 inherited entries is not exactly its \
                     policy, digest and count"
                );
            }
            let indented = format!("{policy:#?}").replace('\n', "\n    ");
            let pretty_is_exact = pretty
                == [
                    "HostRunner {".to_owned(),
                    format!("    policy: {indented},"),
                    format!("    digest: {digest:?},"),
                    format!("    inherited_entries: {count},"),
                    "    ..".to_owned(),
                    "}".to_owned(),
                ]
                .join("\n");
            if count == 0 {
                assert!(
                    pretty_is_exact,
                    "the pretty form of a runner with 0 inherited entries is not exactly its \
                     policy, digest and count"
                );
            } else {
                assert!(
                    pretty_is_exact,
                    "the pretty form of a runner with 3 inherited entries is not exactly its \
                     policy, digest and count"
                );
            }
            for (form, shown) in [("compact", &compact), ("pretty", &pretty)] {
                for (name, value) in inherited {
                    assert!(
                        !shown.contains(name) && !shown.contains(value),
                        "the {form} form of a runner with {count} inherited entries shows \
                         `{name}` or its value"
                    );
                }
                assert!(
                    !shown.contains(marker),
                    "the {form} form of a runner with {count} inherited entries shows a path of \
                     its managed repository"
                );
                assert!(
                    !shown.contains(cached),
                    "the {form} form of a runner with {count} inherited entries shows the PATH \
                     of a program lookup it cached"
                );
            }
        }
    }

    #[test]
    fn host_environment_does_not_implement_debug() {
        trait LacksDebug {
            const IMPLEMENTS_DEBUG: bool = false;
        }

        impl<T: ?Sized> LacksDebug for T {}

        struct DebugProbe<T: ?Sized>(std::marker::PhantomData<T>);

        impl<T: std::fmt::Debug> DebugProbe<T> {
            const IMPLEMENTS_DEBUG: bool = true;
        }

        struct NoForm;

        let answers = [
            <DebugProbe<KeyCase>>::IMPLEMENTS_DEBUG,
            <DebugProbe<NoForm>>::IMPLEMENTS_DEBUG,
            <DebugProbe<HostEnvironment>>::IMPLEMENTS_DEBUG,
        ];
        assert_eq!(
            answers,
            [true, false, false],
            "the trait system's answers, in order: `KeyCase` implements `Debug`, `NoForm` lacks \
             it, and `HostEnvironment` must not implement `Debug`"
        );
    }
}
