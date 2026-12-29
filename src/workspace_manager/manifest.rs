//! Repair materialization outcomes, conflict-resolution manifests, and failed
//! proposal cherry-pick states.
//!
//! Pure value types and manifest parser; zero I/O or subprocess spawns.

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/workspace_manager.rs` inherits that file's inner
// `#![allow(clippy::disallowed_methods, disallowed_types, disallowed_macros)]`
// unless it says otherwise -- `PR6-LANEF-004`. Nothing here reaches a governed
// primitive, so all three are forbidden and this module takes no
// `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::OsString;
use std::path::Path;

use crate::topology::paths::PathSet;

use super::WorkspaceManager;

/// What a repair materialization observed in its worktree; see
/// [`WorkspaceManager::repair_materialize`].
///
/// The three shapes a `git cherry-pick --no-commit` of a protected source
/// candidate reaches without being an error. `attempt_started` records the
/// corresponding `Materialization` before the worker is spawned; the wire's
/// fourth variant, `Retained`, is a same-generation retry's, and no
/// materialization runs for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Materialized {
    /// The candidate's change applied and the index now carries it.
    Clean,
    /// The change conflicted; the index carries unmerged entries and the
    /// worker's first job is to resolve them.
    Conflict,
    /// The change is already present on this base, so the index carries
    /// nothing new. `repairs.empty_source`: "an Empty observation proceeds as
    /// an ordinary attempt; an empty diff fails under the existing rule".
    Empty,
}

/// The resolution manifest: the file a repair worker writes at the root of
/// its worktree to say which conflicted paths it resolved, and how.
///
/// `DESIGN.md` §26.4: the worker "resolves each conflicted file with its file
/// tools and records the paths it resolved in the run's resolution manifest;
/// it runs no git command, because the engine owns git (§4)". The manifest is
/// what makes that sentence hold. An edit profile has file tools and gate
/// commands and nothing else (§16, §20), so no worker can stage a resolution
/// — PR #249's second repair round measured it for all three adapters, and
/// Codex's `workspace-write` sandbox keeps `.git` read-only, the one switch
/// that admits `git add` admitting `git commit` with it. And the index alone
/// cannot say whether an unmerged entry was *resolved* or *abandoned*: a
/// `-merge` binary conflict resolved keep-ours is, in the file bytes,
/// identical to one the worker never touched. So the declaration carries the
/// intent: the engine stages what is declared
/// ([`WorkspaceManager::candidate_stage`]) and refuses what is not.
///
/// One line per path: `resolved <path>` for a path whose working-tree content
/// (or absence) is the resolution, `deleted <path>` for a path resolved by
/// deleting it. Blank lines and `#` comments are skipped. A leading list
/// bullet, one colon after the keyword, and backticks or double quotes around
/// the path are tolerated; `./` in front of the path is dropped; a Windows
/// worker's `\r\n` and backslashes read as their Unix spellings. A quoted
/// path is taken exactly, so a name that begins or ends with whitespace is
/// written in quotes (`resolved " c.txt "`); an unquoted one is trimmed.
/// Anything else — a second colon, a keyword that is neither word, a line
/// with no path — is a malformed manifest ([`ResolutionManifest::parse`]),
/// and a capture that reads one stages nothing.
///
/// A path is spelt as the index spells it ([`Declaration::names`]): the same
/// characters, in the same case and the same Unicode form. A spelling that
/// differs only by case matches nothing and, declared beside the index's
/// spelling with the other keyword, is refused as a contradiction on every
/// platform, because on a case-insensitive filesystem the two name one file
/// (`plan_resolutions` in `engine::topology::attempt`). A spelling in another
/// Unicode normalization form is not read as an alias: it matches nothing,
/// and a pair that differs only in normalization form is not refused — the
/// boundary `PR249-MANIFEST-NORMALIZATION-ALIAS` records, since the standard
/// library carries no normalization tables.
///
/// A root-level file, deliberately: the Claude adapter denies the worker
/// every write under `.upstroke/`, `.git/` and `.claude/`, and the run
/// directory is not in a task worktree at all. The name is reserved for the
/// protocol, and what the reservation means is stated exactly by
/// [`ManifestName`]: the worker's manifest — an untracked regular file of
/// this name, under whatever spelling the checkout lists it by, since a
/// checkout that folds case may hold the worker's write under a case variant
/// of the name ([`ManifestName::Manifest`]'s `spelling`) — is never part of a
/// candidate, because [`WorkspaceManager::candidate_stage`] excludes it, by
/// that spelling, from the `add -A` whenever the ignore rules would not
/// already keep it out, and stages whatever the index still held under the
/// name when the file stands where a directory was; a file of this name the
/// repository *tracks* — as spelt, or
/// in another case, which on a checkout that folds case is the same file —
/// or a directory of this name, is the repository's own and not a manifest at
/// all, so an ordinary capture stages it like any other path and a conflict
/// repair — which has to read the manifest — is refused before it stages
/// anything ([`WorkspaceManager::resolution_manifest`]). A repository that
/// tracks a file of this name in any case therefore cannot run the
/// conflict-repair protocol, and is told so rather than having its file read
/// as declarations.
///
/// **The manifest does not outlive a capture that completes with it.** The
/// capture that reads it and stages what it declares removes it, and one that
/// finds nothing for it to govern removes it unread — `candidate_stage`
/// removes the worker's file whatever the capture did with it, as the last
/// step of its staging — so that a declaration is applied once, by the
/// capture of the attempt that wrote it: a same-generation retry that revises
/// a resolution writes the manifest again, and one that revises nothing
/// writes nothing, its edits and deletions captured by the ordinary `add -A`
/// like any path's. Four captures leave a manifest standing: one refused before
/// anything is staged, because a Git repository stands in the worktree
/// (`Workspace::repository_problem`, asked before the manifest is looked for)
/// or a path under a filter does (`Workspace::filter_problem`, asked after it
/// was read); one that refuses the manifest, which stages nothing either; one
/// that `candidate_stage` refuses when it asks again before its `add -A`, which
/// stages only the declared resolutions and the changes under a directory the
/// manifest displaced; and one that does not reach the removal — a Git error at
/// the declared staging or the `add -A`, a held `index.lock`, the process
/// killed — which leaves whatever it had staged in the index (PR #249's
/// sixth-round manifest-contract review
/// executed the first two causes). A further capture of that worktree would
/// read the manifest again; the driver makes none, since no refusal is
/// resumable and a capture error interrupts
/// the attempt, and each closes the generation, so the next attempt is a
/// fresh generation and worktree (`design/26` §26.4; until that round this
/// paragraph said only a refused manifest stays and that the next capture
/// reads it). Nothing else leaves a manifest standing. Until PR #249's fifth
/// repair round a manifest the capture did not read was kept, on the argument
/// that nothing could govern it later; its adequacy and manifest-contract
/// reviews each declared a settled deletion again while nothing was governed,
/// recreated the path in the next attempt, and had the attempt after that
/// read the standing declaration and delete the replacement — the index's
/// resolve-undo record survives a deletion, and an ordinary addition puts the
/// path back under it, so an empty governed set says nothing about the next
/// capture's.
pub const RESOLUTION_MANIFEST: &str = ".upstroke-resolved";

/// The manifest word for a path whose working-tree content is the resolution.
pub const RESOLVED_KEYWORD: &str = "resolved";

/// The manifest word for a path resolved by deleting it.
pub const DELETED_KEYWORD: &str = "deleted";

/// How the worker declared one conflicted path resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionKind {
    /// `resolved <path>`: whatever the working tree holds at the path is the
    /// resolution — the bytes the worker wrote, or, where its tools removed
    /// the file, its absence (`git add` stages a removal too).
    Resolved,
    /// `deleted <path>`: the path is resolved by deleting it, whether or not
    /// the file is still there. A worker whose file tools cannot delete says
    /// so here, and the engine's `git rm` removes it.
    Deleted,
}

/// One line of a parsed manifest: a path as the worker spelt it, and how it
/// says the path is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub path: String,
    pub kind: ResolutionKind,
}

impl Declaration {
    /// Whether this declaration names `index_path`, an unmerged entry as the
    /// index spells it (forward slashes, relative to the worktree root).
    ///
    /// Compared as paths, not as strings: `std::path` reads a Windows
    /// worker's backslashes as separators on Windows and as ordinary bytes
    /// elsewhere, which is what each platform's Git does with them too.
    #[must_use]
    pub fn names(&self, index_path: &str) -> bool {
        Path::new(&self.path)
            .components()
            .eq(Path::new(index_path).components())
    }

    /// Whether this declaration spells `index_path` in another case: the same
    /// components once every character is lowercased, and not the same
    /// components as written.
    ///
    /// The alias is read for one purpose, refusing: a case-insensitive
    /// filesystem reads `dir/c.txt` and `Dir/C.txt` as one file, so a manifest
    /// that declares one `resolved` and the other `deleted` contradicts itself
    /// there, and a manifest whose only declaration of an entry is in the
    /// wrong case names that file on such a filesystem and nothing on a
    /// case-sensitive one. Both are refused on every platform, so that a
    /// manifest means the same thing wherever it is read; neither is ever
    /// matched, so staging keeps the index's spelling. Only case is folded,
    /// and it is folded **one character at a time** (`char::to_lowercase`),
    /// never as a string: `str::to_lowercase` is contextual, and turns a
    /// final capital sigma into `ς` while leaving `σ` alone, so it read `ΟΣ`
    /// and `οσ` — an ordinary capital/small pair, and one file on Windows,
    /// measured on the guest — as different names, and PR #249's fourth-round
    /// manifest-contract and adequacy reviews each captured the contradiction
    /// unrefused. A pair that differs by `σ` against `ς` is not an alias here,
    /// which is what the guest's filesystem says of it too. No tables the
    /// standard library lacks are consulted, and Unicode normalization forms
    /// are not compared ([`RESOLUTION_MANIFEST`]).
    #[must_use]
    pub fn names_in_another_case(&self, index_path: &str) -> bool {
        let fold = |path: &str| -> Vec<String> {
            Path::new(path)
                .components()
                .map(|component| {
                    component
                        .as_os_str()
                        .to_string_lossy()
                        .chars()
                        .flat_map(char::to_lowercase)
                        .collect()
                })
                .collect()
        };
        !self.names(index_path) && fold(&self.path) == fold(index_path)
    }
}

/// What holds the root-level name the resolution manifest reserves
/// ([`RESOLUTION_MANIFEST`]) in a task worktree, read by
/// [`WorkspaceManager::manifest_name`].
///
/// The reservation is a name, and a name can be taken. This is the whole
/// statement of what the engine treats as its own and what it does not: the
/// worker's manifest is an **untracked regular file**; everything else that can
/// hold the name is the repository's, and so is the name itself when the index
/// holds it in another case. `candidate_stage` and `resolution_manifest` both
/// decide from this one reading, so the exclusion and the read cannot disagree
/// about which file is the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestName {
    /// Nothing is at the path, and the index holds no entry at the name.
    Absent,
    /// An untracked regular file: the worker's manifest. `spelling` is the
    /// name as the checkout lists the file — `git ls-files --others` walks
    /// the directory and reports the entry it finds — which is the name as
    /// written except on a checkout that folds case, where the worker's write
    /// to `.upstroke-resolved` may have landed in an entry the directory
    /// already held under another case (PR #249's fifth-round
    /// manifest-contract review, natively on the Windows guest: the worker
    /// created `.Upstroke-Resolved`, wrote its declaration through the
    /// lowercase name, and the exact-spelling reads listed nothing, so the
    /// file was classified ignored, staged into the candidate by the bare
    /// `add -A` with its declaration text, and left on disk). The exclusion
    /// and the removal name the file by this spelling, and the read opens it
    /// by this spelling, so the three cannot identify different files; on a
    /// checkout that does not fold case an untracked case variant beside the
    /// worker's file is a second file, staged as one. `ignored` is whether
    /// the repository's ignore rules keep the file out of `add -A` by
    /// themselves — when they do, no exclusion is needed, and one exactly
    /// naming an ignored path makes `git add` fail (measured on git 2.43: the
    /// exclusion item is matched against the ignored paths it collects, and
    /// `add` exits 1 "The following paths are ignored"). `displaces_directory`
    /// is whether the index still holds entries *under* the name — a
    /// directory of the repository's whose files the working tree no longer
    /// holds, since a regular file stands where it was. The exclusion is a
    /// directory prefix as well as a name, and would keep the deletion of
    /// every one of them out of the candidate (PR #249's fourth-round
    /// manifest-contract review: `.upstroke-resolved/data.txt` deleted with
    /// its directory, a manifest written at the name, and the captured tree
    /// still holding the file), so `candidate_stage` stages what the index
    /// held under the name by its own pathspec first — with `add -u`, which
    /// walks the index and never the directory, because the `add -A` the
    /// fourth round used collected the ignored regular file at the name as a
    /// path its pathspec named and exited 1 after staging the deletion (PR
    /// #249's fifth-round regression review).
    Manifest {
        spelling: String,
        ignored: bool,
        displaces_directory: bool,
    },
    /// The index holds an entry at the name, at any stage — as the name is
    /// spelt, or in another case: a file the repository tracks, so
    /// application data, whatever the working tree holds there now.
    /// `spelling` is the index's. A case variant is the repository's on every
    /// platform, so that a repository means one thing wherever it is checked
    /// out: on a checkout that folds case the worker's write to the lowercase
    /// name *is* a write to that file — PR #249's fourth-round
    /// manifest-contract review, natively on the Windows guest: the tracked
    /// `.UPSTROKE-RESOLVED` overwritten, both exact-spelling reads empty, the
    /// declaration text staged into the candidate under the tracked name —
    /// and on one that does not, the protocol would run for a plan that
    /// cannot run elsewhere.
    Tracked { spelling: String },
    /// Untracked and not a regular file — a directory (`.upstroke-resolved/`
    /// with contents of the repository's own), a symbolic link, or something
    /// else. `what` names it for the refusal.
    Other { what: &'static str },
}

/// The one entry among `records` that is `name`: the record spelt as `name`
/// is when there is one, and otherwise the record that differs from it by
/// ASCII case alone.
///
/// The rule [`WorkspaceManager::manifest_name`] applies to the index's
/// records and to the directory's alike, so that a tracked name and an
/// untracked one are found the same way. Exact first: on a checkout that does
/// not fold case an entry at the name and one at a variant are two files and
/// the one spelt as written is the manifest's; on one that does, the two
/// cannot both exist, and whichever spelling the checkout holds is where the
/// worker's write went (PR #249's fourth- and fifth-round manifest-contract
/// reviews, natively on the Windows guest: a tracked `.UPSTROKE-RESOLVED`,
/// then an untracked `.Upstroke-Resolved`, each the lowercase name's file).
/// `name` has only ASCII to fold, which is why `eq_ignore_ascii_case` is the
/// whole comparison; entries under the name (`<name>/…`) are neither equal
/// nor a case of it.
pub(super) fn name_spelling<'a>(records: &[&'a [u8]], name: &[u8]) -> Option<&'a [u8]> {
    records
        .iter()
        .copied()
        .find(|record| *record == name)
        .or_else(|| {
            records
                .iter()
                .copied()
                .find(|record| record.eq_ignore_ascii_case(name))
        })
}

/// One conflicted path's declared resolution, reconciled against the index
/// and ready to be staged by [`WorkspaceManager::candidate_stage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredResolution {
    /// The path as the index spells it, never as the manifest did.
    pub path: String,
    pub kind: ResolutionKind,
}

impl DeclaredResolution {
    /// The staging command the engine runs for this resolution inside
    /// `Object.CandidateStage`: `git add -- :(literal)<path>` or
    /// `git rm --quiet --force -- :(literal)<path>`. A deletion whose path a
    /// link leads to, or where a folder stands now, is staged by
    /// [`WorkspaceManager::RESOLUTION_RM_CACHED_ARGV`] instead, with the same
    /// pathspec (`WorkspaceManager::resolution_argv`).
    ///
    /// `:(literal)` because the path is an exact index entry and not a
    /// pattern: without it `a[1].txt` is a glob, and a path beginning with
    /// `:` is pathspec magic. The fixed words are
    /// [`WorkspaceManager::RESOLUTION_ADD_ARGV`] and
    /// [`WorkspaceManager::RESOLUTION_RM_ARGV`], kept as lists for the reason
    /// [`WorkspaceManager::CANDIDATE_STAGE_ARGV`] gives.
    #[must_use]
    pub fn argv(&self) -> Vec<OsString> {
        let fixed: &[&str] = match self.kind {
            ResolutionKind::Resolved => &WorkspaceManager::RESOLUTION_ADD_ARGV,
            ResolutionKind::Deleted => &WorkspaceManager::RESOLUTION_RM_ARGV,
        };
        let mut argv: Vec<OsString> = fixed.iter().map(OsString::from).collect();
        argv.push(OsString::from(format!(":(literal){}", self.path)));
        argv
    }
}

/// What the worker's resolution manifest said, as read at capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolutionManifest {
    /// No manifest was written: nothing is declared resolved.
    Absent,
    /// Every line parsed. Duplicates are kept as written; the capture
    /// reconciles them against the index's unmerged entries.
    Declared(Vec<Declaration>),
    /// A line that is neither form, or a file that is not UTF-8. Nothing is
    /// staged from such a manifest; `detail` is what the worker is told.
    Malformed { detail: String },
}

impl ResolutionManifest {
    /// Read a manifest's text under the grammar [`RESOLUTION_MANIFEST`]
    /// states.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut declared = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // A list bullet in front of the line is tolerated, once.
            let line = line
                .strip_prefix('-')
                .or_else(|| line.strip_prefix('*'))
                .map_or(line, str::trim_start);
            let Some((keyword, rest)) = line.split_once(char::is_whitespace) else {
                return Self::malformed(index, raw);
            };
            // One colon after the keyword is tolerated; `resolved:::` is not the
            // grammar, and `trim_end_matches` read it as if it were.
            let kind = match keyword.strip_suffix(':').unwrap_or(keyword) {
                RESOLVED_KEYWORD => ResolutionKind::Resolved,
                DELETED_KEYWORD => ResolutionKind::Deleted,
                _ => return Self::malformed(index, raw),
            };
            let path = unquoted(rest.trim());
            if path.is_empty() {
                return Self::malformed(index, raw);
            }
            declared.push(Declaration {
                path: path.to_owned(),
                kind,
            });
        }
        Self::Declared(declared)
    }

    fn malformed(index: usize, raw: &str) -> Self {
        Self::Malformed {
            detail: format!(
                "line {} of `{RESOLUTION_MANIFEST}` is neither `{RESOLVED_KEYWORD} <path>` nor \
                 `{DELETED_KEYWORD} <path>`: {}",
                index + 1,
                raw.trim_end()
            ),
        }
    }
}

/// A manifest path without the quoting and the `./` a worker may have put
/// around it.
///
/// What is inside the quotes is the path, exactly: a quoted `" c.txt "` names
/// the index entry ` c.txt `, spaces and all, which is what quoting is for. An
/// earlier version trimmed inside the quotes as well, so the quoted form could
/// not name an entry whose name begins or ends with whitespace, and PR #249's
/// manifest-contract review refused the real conflicted entry that way.
fn unquoted(path: &str) -> &str {
    let path = ['`', '"']
        .into_iter()
        .find_map(|quote| path.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(path);
    let path = path.strip_prefix("./").unwrap_or(path);
    if cfg!(windows) {
        path.strip_prefix(".\\").unwrap_or(path)
    } else {
        path
    }
}

/// What a failed proposal cherry-pick left behind; see
/// [`WorkspaceManager::proposal_state`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposalState {
    /// The pick stopped on unmerged entries at these paths.
    Conflict { paths: PathSet },
    /// The candidate's change is already wholly present on the head.
    Empty,
    /// Neither shape: the pick failed for a reason the inspection does not
    /// classify, described as what was seen.
    Unclassified { detail: String },
}
