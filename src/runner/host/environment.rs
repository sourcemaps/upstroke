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
            Self::Insensitive => left
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.to_string_lossy()),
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
        let (Some(common), Some(included)) = (path_bytes(common_dir), path_bytes(include)) else {
            return Err(refuse(NOT_UNICODE));
        };
        let mut outside_ascii = !common.is_ascii();
        let included = rule.spelling(&included);
        let common = condition_path(common_dir, rule, &mut folds).map_err(|why| refuse(&why))?;
        let mut linked = b"/".to_vec();
        let folded =
            folds(common_dir, OsStr::new("refs")).map_err(|why| refuse(&unmeasured(why)))?;
        matched(&mut linked, b"worktrees", folded);
        linked.extend_from_slice(b"/*");
        let mut conditions = vec![common.clone(), [common, linked].concat()];
        // Git resolves a linked work tree's own Git directory before it matches a condition, so
        // where `worktrees` is a link the second condition names a path Git never sees, and a
        // third names where the link resolves. The Windows rule's spelling sets aside the
        // verbatim prefix `canonicalize` adds there.
        let registry = common_dir.join("worktrees");
        let resolved = match std::fs::symlink_metadata(&registry) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            _ => {
                let resolved = std::fs::canonicalize(&registry).map_err(|error| {
                    refuse(&format!(
                        "its entry {} cannot be resolved ({error}), so it cannot tell where Git \
                         finds the work trees linked to it",
                        registry.display()
                    ))
                })?;
                let spelled = |path: &Path| path_bytes(path).map(|bytes| rule.spelling(&bytes));
                (spelled(&resolved) != spelled(&registry)).then_some(resolved)
            }
        };
        if let Some(resolved) = resolved {
            outside_ascii |= !resolved.as_os_str().is_ascii();
            let mut condition = condition_path(&resolved, rule, &mut folds).map_err(|why| {
                refuse(&format!(
                    "{} resolves to {}: {why}",
                    registry.display(),
                    resolved.display()
                ))
            })?;
            condition.extend_from_slice(b"/*");
            conditions.push(condition);
        }
        let mut parameters = Vec::new();
        for condition in &conditions {
            if !parameters.is_empty() {
                parameters.push(b' ');
            }
            let key = [
                b"includeIf.".as_slice(),
                rule.keyword().as_bytes(),
                condition,
                b".path",
            ]
            .concat();
            parameters.extend(single_quoted(&key));
            parameters.push(b'=');
            parameters.extend(single_quoted(&included));
        }
        // A filesystem may reach a name outside ASCII in spellings the conditions, matched
        // byte by byte, do not name: another case, another Unicode normalisation. The setting
        // itself matches no path, and Git takes its last value. The cost: under such a path
        // every repository a role reads is read as recorded, one it made itself included.
        if outside_ascii {
            parameters.extend_from_slice(b" 'core.useReplaceRefs'='false'");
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

const NOT_UNICODE: &str =
    "a path is not valid Unicode, which Git for Windows cannot read from its environment";

fn unmeasured(why: String) -> String {
    format!(
        "it could not look the directories on that path up in another case ({why}), so it \
         cannot tell where Git must match the path with case and where without"
    )
}

/// `path` as a `gitdir:` condition matches it, component by component: a component the
/// directory holding it folds carries both cases of each ASCII letter, and every other byte is
/// escaped as it was. The error is why no condition can name it.
fn condition_path(
    path: &Path,
    rule: GitdirRule,
    folds: &mut impl FnMut(&Path, &OsStr) -> Result<bool, String>,
) -> Result<Vec<u8>, String> {
    let Some(bytes) = path_bytes(path) else {
        return Err(NOT_UNICODE.to_owned());
    };
    if rule.spelling(&bytes).contains(&b'\n') {
        return Err(
            "its path contains a newline, which Git cannot read in a configuration key".to_owned(),
        );
    }
    let mut condition = Vec::new();
    let mut parent = PathBuf::new();
    for component in path.components() {
        let Some(bytes) = path_bytes(Path::new(component.as_os_str())) else {
            return Err(NOT_UNICODE.to_owned());
        };
        match component {
            Component::Prefix(_) => matched(&mut condition, &rule.spelling(&bytes), false),
            Component::RootDir => condition.push(b'/'),
            Component::Normal(name) => {
                let folded = folds(&parent, name).map_err(unmeasured)?;
                if condition.last().is_some_and(|last| *last != b'/') {
                    condition.push(b'/');
                }
                matched(&mut condition, &rule.spelling(&bytes), folded);
            }
            Component::CurDir | Component::ParentDir => {
                return Err(String::from(
                    "its path holds a `.` or `..` component, which the path Git matches never \
                     does",
                ));
            }
        }
        parent.push(component);
    }
    Ok(condition)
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
            base: std::env::vars_os().collect(),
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

    #[cfg(unix)]
    #[test]
    fn a_registry_that_is_a_link_is_matched_where_it_resolves() {
        use crate::workspace_manager::fixture::{create_dir, link_directory};
        let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "registry-link")
            .expect("a scratch tree");
        let root = std::fs::canonicalize(tree.path()).expect("the scratch tree's canonical path");
        let include = root.join("recorded-objects.gitconfig");
        let quoted = |text: &str| text.replace('\'', r"'\''");
        // A path as a condition spells it when nothing folds: each glob byte escaped, then quoted.
        let condition = |path: &Path| {
            let mut escaped = String::new();
            for character in path.to_string_lossy().chars() {
                if matches!(character, '\\' | '*' | '?' | '[' | ']') {
                    escaped.push('\\');
                }
                escaped.push(character);
            }
            quoted(&escaped)
        };
        let included = quoted(&include.to_string_lossy());
        let absent = root.join("absent").join(".git");
        create_dir(&absent);
        let real = root.join("real").join(".git");
        create_dir(&real.join("worktrees"));
        let linked = root.join("linked").join(".git");
        create_dir(&linked.join("registry"));
        link_directory(Path::new("registry"), &linked.join("worktrees"));
        for (common, resolved) in [
            (&absent, None),
            (&real, None),
            (&linked, Some(linked.join("registry"))),
        ] {
            let scope =
                ManagedRepository::matching(common, &include, GitdirRule::Posix, |_, _| Ok(false))
                    .expect("a repository the runner can scope");
            let mut expected = entries(
                &format!("gitdir:{}", condition(common)),
                "worktrees",
                &included,
            );
            if let Some(resolved) = &resolved {
                expected.push(format!(
                    " 'includeIf.gitdir:{}/*.path'='{included}'",
                    condition(resolved)
                ));
            }
            assert_eq!(
                scope.parameters(),
                expected,
                "{}: Git matches a linked work tree's own Git directory where `worktrees` \
                 resolves, so a `worktrees` that resolves elsewhere, here to {resolved:?}, gets \
                 a condition of its own after the two, and an absent or real one gets none",
                common.display()
            );
        }
        let dangling = root.join("dangling").join(".git");
        create_dir(&dangling);
        let entry = dangling.join("worktrees");
        link_directory(Path::new("registry"), &entry);
        let error = std::fs::canonicalize(&entry).expect_err("a link whose target is missing");
        let refused =
            ManagedRepository::matching(&dangling, &include, GitdirRule::Posix, |_, _| Ok(false))
                .expect_err("a `worktrees` nobody could resolve names no directory to match")
                .to_string();
        assert!(
            refused.contains(&entry.display().to_string()) && refused.contains(&error.to_string()),
            "the refusal names the entry and why it could not be resolved: {refused}"
        );
    }

    #[test]
    fn only_a_path_outside_ascii_ends_its_entries_with_the_setting_itself() {
        let root = std::env::temp_dir();
        let include = root.join("recorded-objects.gitconfig");
        let entry = "'core.useReplaceRefs'='false'";
        for (common, accented) in [
            (root.join("repo").join(".git"), false),
            (root.join("caf\u{e9}").join(".git"), true),
            (root.join("caf\u{e9}").join("repo").join(".git"), true),
        ] {
            let scope =
                ManagedRepository::matching(&common, &include, GitdirRule::native(), |_, _| {
                    Ok(false)
                })
                .expect("an absolute path Git can read in a key");
            let parameters = scope.parameters().to_string_lossy();
            if accented {
                assert!(
                    parameters.ends_with(&format!(" {entry}"))
                        && parameters.matches(entry).count() == 1,
                    "{}: no condition can name every spelling of a path outside ASCII, so the \
                     entries end, once, with the setting itself: {parameters}",
                    common.display()
                );
            } else {
                assert!(
                    !parameters
                        .to_ascii_lowercase()
                        .contains("core.usereplacerefs"),
                    "{}: an ASCII path keeps the two includes alone: {parameters}",
                    common.display()
                );
            }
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
