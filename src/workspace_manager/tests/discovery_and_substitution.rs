#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// Every entry under `top`, by path relative to it: its kind, its permission
/// bits, and a file's bytes or a link's target. What "untouched" is measured by.
pub(super) fn root_state(top: &Path) -> Vec<(PathBuf, String)> {
    fn mode(metadata: &fs::Metadata) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            metadata.permissions().mode()
        }
        #[cfg(not(unix))]
        {
            u32::from(metadata.permissions().readonly())
        }
    }
    let mut state = Vec::new();
    let mut pending = vec![top.to_path_buf()];
    while let Some(path) = pending.pop() {
        let metadata = fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("the state of {}: {error}", path.display()));
        let relative = path.strip_prefix(top).expect("under the top").to_path_buf();
        let kind = if metadata.file_type().is_symlink() {
            format!(
                "link to {}",
                fs::read_link(&path).expect("the link").display()
            )
        } else if metadata.is_dir() {
            for entry in fs::read_dir(&path).expect("list the directory") {
                pending.push(entry.expect("an entry").path());
            }
            format!("directory {:o}", mode(&metadata))
        } else {
            format!(
                "file {:o} {:?}",
                mode(&metadata),
                fs::read(&path).expect("the file's bytes")
            )
        };
        state.push((relative, kind));
    }
    state.sort();
    state
}

pub(super) const SCAFFOLDING: [&str; 5] = ["intents", "tasks", "merge", "snapshots", "hooks-none"];

/// Run `body`, returning its panic message if it panicked.
///
/// **The panic hook is deliberately left alone.** An earlier version took it,
/// installed a no-op and restored it afterwards, to keep intentional panics
/// out of the test output. The hook is process-global and these tests run in
/// parallel, so two of them interleaving —
/// `A` takes `H` installs `a`; `B` takes `a` installs `b`; `A` restores `H`;
/// `B` restores `a` — leaves the process running with a no-op hook for good,
/// and every later panic anywhere in the suite loses its message and
/// backtrace. Tidy output is not worth that: the noise below is a few lines,
/// and the alternative silently disarms the diagnostics of every other test.
pub(super) fn panic_message(body: impl FnOnce()) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body))
        .err()
        .map(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_else(|| "<non-string panic payload>".to_owned())
        })
}

/// The refusal `sampled_command` gives for a site it does not handle. Matched
/// rather than assumed, so a panic for any *other* reason is not silently read
/// as absence — see [`has_sampling_command`].
const NO_SAMPLING_COMMAND: &str = "is not one of the four commands the contract samples";

/// Whether `sampled_command` handles `site`, distinguishing "does not handle
/// it" from "blew up for some other reason".
///
/// Treating *every* panic as absence was a real hole: an arm added to
/// `sampled_command` but omitted from `SAMPLED_SITES` — validating its slot
/// and panicking because the test supplies a task slot — read as absent, which
/// matched its absence from the list, and the drift went undetected. Measured.
pub(super) fn has_sampling_command(site: EffectSiteId, fixture: &Fixture, slot: &Slot) -> bool {
    match panic_message(|| {
        let _unused = sampled_command(site, fixture, slot);
    }) {
        None => true,
        Some(message) if message.contains(NO_SAMPLING_COMMAND) => false,
        Some(message) => panic!(
            "`{}` panicked for a reason other than being unsampled, so this test cannot \
                 tell whether it has a command: {message}",
            site.name()
        ),
    }
}

/// Every funnel primitive, listed here rather than in production (§12: a
/// test-only item mid-file cuts the effects census's production region) and
/// pinned complete by the exhaustive match below, which stops compiling when
/// a variant is added without a place in the list.
pub(super) fn every_primitive() -> Vec<Primitive> {
    use Primitive as P;
    let all = vec![
        P::CreateExecutionRoot,
        P::RemoveExecutionRoot,
        P::WriteIntent,
        P::RemoveIntent,
        P::AddWorktree,
        P::VerifyWorktree,
        P::RemoveWorktree,
        P::CandidateStage,
        P::CandidateWriteTree,
        P::ProposalCherryPick,
        P::RepairMaterialize,
        P::SnapshotCommitTree,
        P::CandidateCommitTree,
        P::CreateRef,
        P::CompareAndSwapRef,
        P::DeleteRef,
    ];
    for primitive in &all {
        match primitive {
            P::CreateExecutionRoot
            | P::RemoveExecutionRoot
            | P::WriteIntent
            | P::RemoveIntent
            | P::AddWorktree
            | P::VerifyWorktree
            | P::RemoveWorktree
            | P::CandidateStage
            | P::CandidateWriteTree
            | P::ProposalCherryPick
            | P::RepairMaterialize
            | P::SnapshotCommitTree
            | P::CandidateCommitTree
            | P::CreateRef
            | P::CompareAndSwapRef
            | P::DeleteRef => {}
        }
    }
    assert_eq!(all.len(), 16, "one entry per variant");
    all
}

/// One generated case's fixture, in the state its primitive needs.
pub(super) struct SubstitutionCase {
    pub(super) fixture: Fixture,
    pub(super) primitive: Primitive,
    pub(super) slot: Option<Slot>,
    pub(super) registration: Option<PathBuf>,
    pub(super) site: EffectSiteId,
    pub(super) refname: String,
    /// The tree of `head`, for the two commit-tree primitives: read here so
    /// that `run` spawns nothing of its own between the plant and the call.
    pub(super) tree: String,
}

impl SubstitutionCase {
    pub(super) fn new(primitive: Primitive) -> Self {
        use Primitive as P;
        let created = !matches!(primitive, P::CreateExecutionRoot);
        let fixture = if created {
            Fixture::created("acted-through")
        } else {
            Fixture::new("acted-through")
        };
        let slot = fixture.task("table", 1);
        let refname = "refs/upstroke/test/table".to_owned();
        let mut registration = None;
        match primitive {
            P::RemoveIntent | P::AddWorktree => {
                fixture
                    .manager
                    .write_intent(&mut NoHooks, &slot)
                    .expect("write the intent");
            }
            P::VerifyWorktree
            | P::RemoveWorktree
            | P::CandidateStage
            | P::CandidateWriteTree
            | P::ProposalCherryPick
            | P::RepairMaterialize => {
                fixture.add_task(&mut NoHooks, "table", 1);
                if primitive == P::RemoveWorktree {
                    let path = fixture.manager.slot_path(&slot);
                    registration = fixture
                        .manager
                        .revalidate_removal(&path)
                        .expect("the registration");
                    assert!(registration.is_some(), "the added worktree is registered");
                }
            }
            P::CompareAndSwapRef | P::DeleteRef => {
                fixture
                    .manager
                    .create_ref_zero_old(
                        &mut NoHooks,
                        RefSite::CreateCandidates,
                        &refname,
                        &fixture.head,
                    )
                    .expect("the ref to move or delete");
            }
            P::CreateExecutionRoot
            | P::RemoveExecutionRoot
            | P::WriteIntent
            | P::SnapshotCommitTree
            | P::CandidateCommitTree
            | P::CreateRef => {}
        }
        let site = match primitive {
            P::CreateExecutionRoot => EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
            P::RemoveExecutionRoot => EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
            P::WriteIntent => slot.write_intent_site(),
            P::RemoveIntent => slot.remove_intent_site(),
            P::AddWorktree => slot.add_site(),
            P::VerifyWorktree => EffectSiteId::Worktree(WorktreeSite::Verify),
            P::RemoveWorktree => slot.remove_site(),
            P::CandidateStage => EffectSiteId::Object(ObjectSite::CandidateStage),
            P::CandidateWriteTree => EffectSiteId::Object(ObjectSite::CandidateWriteTree),
            P::ProposalCherryPick => EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            P::RepairMaterialize => EffectSiteId::Object(ObjectSite::RepairMaterialize),
            P::SnapshotCommitTree => EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            P::CandidateCommitTree => EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            P::CreateRef => EffectSiteId::Ref(RefSite::CreateCandidates),
            P::CompareAndSwapRef => EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            P::DeleteRef => EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        };
        let slot = if matches!(
            primitive,
            P::CreateExecutionRoot
                | P::RemoveExecutionRoot
                | P::SnapshotCommitTree
                | P::CandidateCommitTree
                | P::CreateRef
                | P::CompareAndSwapRef
                | P::DeleteRef
        ) {
            None
        } else {
            Some(slot)
        };
        let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
        Self {
            fixture,
            primitive,
            slot,
            registration,
            site,
            refname,
            tree,
        }
    }

    pub(super) fn paths(&self) -> Vec<(PathBuf, PathBuf, Leaf)> {
        self.fixture
            .manager
            .acted_through_paths(
                self.primitive,
                self.slot.as_ref(),
                self.registration.as_deref(),
            )
            .expect("the table resolves for a case built for it")
    }

    /// The other half of the table for this case.
    pub(super) fn discovery_paths(&self) -> Vec<(PathBuf, Leaf)> {
        self.fixture
            .manager
            .git_discovery_paths(self.primitive, self.slot.as_ref())
            .expect("the table resolves for a case built for it")
    }

    /// A second slot's checkout, added beside the case's own: the working
    /// directory no primitive's table names. `None` before the execution
    /// root exists, which is the one case that cannot have one.
    pub(super) fn sibling_checkout(&self) -> Option<PathBuf> {
        if self.primitive == Primitive::CreateExecutionRoot {
            return None;
        }
        let sibling = self.fixture.add_task(&mut NoHooks, "sibling", 1);
        Some(self.fixture.manager.slot_path(&sibling))
    }

    /// Where `candidate` is for this case, or `None` when this case has no
    /// such directory to poison — an unbuilt execution root, or a slot whose
    /// checkout the primitive has not created yet.
    fn candidate_path(&self, candidate: Candidate, sibling: Option<&Path>) -> Option<PathBuf> {
        let manager = &self.fixture.manager;
        let present = |path: PathBuf| path.is_dir().then_some(path);
        match candidate {
            Candidate::ManagedBase => present(self.fixture.base.clone()),
            Candidate::SlotCheckout => present(manager.slot_path(self.slot.as_ref()?)),
            Candidate::SiblingCheckout => present(sibling?.to_path_buf()),
            Candidate::SlotParent => present(manager.execution_root().join("tasks")),
            Candidate::ExecutionRoot => present(manager.execution_root().to_path_buf()),
            Candidate::PrivateRoot => present(self.fixture.private.clone()),
        }
    }

    pub(super) fn run(&self, hooks: &mut dyn EffectHooks) -> Result<(), UpstrokeError> {
        use Primitive as P;
        let manager = &self.fixture.manager;
        let slot = self.slot.as_ref();
        let head = &self.fixture.head;
        let side = &self.fixture.side;
        let slot_of = || slot.expect("a slot primitive has a slot");
        match self.primitive {
            P::CreateExecutionRoot => manager.create_execution_root(hooks),
            P::RemoveExecutionRoot => manager
                .remove_execution_root(hooks, RootRemoval::AtFinalization)
                .map(drop),
            P::WriteIntent => manager.write_intent(hooks, slot_of()),
            P::RemoveIntent => manager.remove_intent(hooks, slot_of()),
            P::AddWorktree => manager.add_worktree(hooks, slot_of(), head).map(drop),
            // The verdict is folded in: a case asks whether the primitive
            // did its work, and a `VerifyFailure` is a report that it could
            // not. The walked cases are unaffected — their refusal is the
            // outer `Err` and arrives before any verdict.
            P::VerifyWorktree => manager
                .verify_worktree(hooks, slot_of(), &Quiescence::AtBase(head.clone()))
                .and_then(|verdict| {
                    verdict.map_err(|failure| UpstrokeError::Git {
                        message: format!("the worktree is not quiescent: {failure:?}"),
                    })
                }),
            P::RemoveWorktree => manager.remove_worktree(hooks, slot_of()),
            P::CandidateStage => manager.candidate_stage(hooks, slot_of(), &[]),
            P::CandidateWriteTree => manager.candidate_write_tree(hooks, slot_of()).map(drop),
            P::ProposalCherryPick => manager
                .proposal_cherry_pick(hooks, slot_of(), side)
                .map(drop),
            P::RepairMaterialize => manager.repair_materialize(hooks, slot_of(), side).map(drop),
            P::SnapshotCommitTree => manager
                .snapshot_commit_tree(hooks, &self.tree, head)
                .map(drop),
            P::CandidateCommitTree => manager
                .candidate_commit_tree(hooks, &self.tree, head, "candidate")
                .map(drop),
            P::CreateRef => {
                manager.create_ref_zero_old(hooks, RefSite::CreateCandidates, &self.refname, head)
            }
            P::CompareAndSwapRef => manager.compare_and_swap_ref(
                hooks,
                RefSite::CompareAndSwapIntegration,
                &self.refname,
                head,
                side,
            ),
            P::DeleteRef => manager.delete_ref_expected_old(
                hooks,
                RefSite::DeleteCandidatePin,
                &self.refname,
                head,
            ),
        }
    }
}

/// A victim's state: its bytes if a file, otherwise every entry's name and
/// kind one level down and every file's bytes.
pub(super) fn snapshot(victim: &Path) -> Vec<(String, Vec<u8>)> {
    let metadata = fs::symlink_metadata(victim).expect("the victim exists");
    if metadata.is_file() {
        return vec![("<file>".to_owned(), fs::read(victim).expect("victim bytes"))];
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(victim).expect("list the victim") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().expect("type");
        let bytes = if kind.is_file() {
            fs::read(entry.path()).expect("file bytes")
        } else if kind.is_dir() {
            b"<dir>".to_vec()
        } else {
            b"<link>".to_vec()
        };
        entries.push((name, bytes));
    }
    entries.sort();
    entries
}

/// Bytes that are neither a Git directory nor a `gitdir:` file. Measured on
/// git 2.43: a child whose working directory holds one of these as its `.git`
/// exits `128` with `fatal: invalid gitfile format: <path>`, so a primitive
/// that runs a child in that directory fails with it and one that runs none
/// there does not notice.
pub(super) const NOT_A_REPOSITORY: &[u8] = b"not a git repository\n";

/// A second repository holding the same objects as the fixture's base, for a
/// planted discovery link to land in: a clone, so a commit or a ref written
/// through the link names objects the victim really holds.
pub(super) fn victim_clone(fixture: &Fixture, name: &str) -> PathBuf {
    let victim = fixture.root.join(name);
    let base = fixture.base.to_string_lossy().into_owned();
    let into = victim.to_string_lossy().into_owned();
    git(
        &fixture.root,
        &["clone", "-q", "--no-hardlinks", &base, &into],
    );
    victim
}

/// Every object the repository at `repo` holds, packed or loose.
pub(super) fn all_objects(repo: &Path) -> String {
    git(
        repo,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
    )
}

/// Drive `site`'s commit-tree funnel through `manager` with the managed base
/// exchanged at the `Before` hook for a link to `victim`, planted at the
/// spelling `base`, and return the refusal.
pub(super) fn exchange_the_base_at_a_commit_tree_funnel(
    fixture: &Fixture,
    manager: &WorkspaceManager,
    base: &Path,
    site: ObjectSite,
    victim: &Path,
) -> UpstrokeError {
    let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    let mut hooks = SubstituteAtBefore {
        site: EffectSiteId::Object(site),
        target: base.to_path_buf(),
        moved: fixture.root.join("base-moved-away"),
        victim: victim.to_path_buf(),
        file_link: false,
    };
    match site {
        ObjectSite::SnapshotCommitTree => {
            manager.snapshot_commit_tree(&mut hooks, &tree, &fixture.head)
        }
        _ => manager.candidate_commit_tree(&mut hooks, &tree, &fixture.head, "candidate"),
    }
    .expect_err("the in-funnel walk sees the exchanged base")
}

/// The refusal a commit-tree funnel owes a base exchanged at its `Before`
/// hook: its reason, and the base in the spelling `manager` holds — the one
/// the refusal is built from, whatever spelling `derive` was handed.
pub(super) fn assert_the_refusal_names_the_held_base(
    label: &str,
    manager: &WorkspaceManager,
    error: &UpstrokeError,
) {
    let message = refusal_of(error);
    assert!(
        message.contains("the managed base is not a real directory")
            && message.contains(&manager.base().display().to_string()),
        "{label}: the refusal must name its reason and the base: {message}"
    );
}

/// A base handed to `derive` in its **8.3 spelling** is refused under the
/// canonical spelling the manager holds, and the assertion
/// `refs_and_intents::the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook`
/// makes holds for it. On the hosted `windows-latest` lane every fixture under
/// `TEMP` reaches `derive` through an 8.3 alias, because `TEMP` there is
/// `C:\Users\RUNNER~1\…`; this builds the case on purpose, so a lane whose
/// `TEMP` is spelled long runs it too.
///
/// The fixture's base and private root are re-spelled through
/// `GetShortPathNameW`, the call that produces aliases like `RUNNER~1`, and a
/// second manager is derived from the re-spelled pair, as `Fixture` derives
/// its own on that lane. Four assertions, in the order a failure reads:
///
/// 1. **The 8.3 spelling is not the canonical one.** 8.3 name creation is a
///    per-volume setting and is often off, and for a path none of whose
///    components has an 8.3 name `GetShortPathNameW` answers the long
///    spelling. Without this assertion, where that answer is the canonical
///    spelling byte for byte, the test still fails, at assertion 3, but later
///    and with a message that does not point at the volume; and where it
///    differs from the canonical spelling only in ASCII case, assertion 3
///    passes, because its `contains` is case-sensitive, and so does every
///    assertion after it: the test passes with nothing re-spelled but case.
///    So this fails first, naming the spellings, rather than passing or
///    skipping: a skip is counted like a pass in the suite's own totals. It
///    compares ignoring ASCII case, and must: with `!=`, a case-only answer
///    passes it and the test is green without the case it exists for. The
///    comparison is with the canonical spelling and not the fixture's,
///    because where `TEMP` is already an alias, as on the hosted lane, the
///    fixture's spelling is one too and re-spelling it need not change it.
/// 2. **`derive` holds the canonical spelling**, not the 8.3 one it was
///    handed.
/// 3. **The assertion `refs_and_intents::the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook`
///    made at `567c4b7f` fails here.** It is
///    the control, with the 8.3 spelling standing where the fixture's stood:
///    the refusal names its reason and does not carry that spelling.
/// 4. **The assertion it makes now passes here**, through the same helper.
#[cfg(windows)]
#[test]
fn a_base_derived_from_its_8dot3_spelling_is_refused_under_the_spelling_the_manager_holds() {
    for (site, label) in [
        (ObjectSite::SnapshotCommitTree, "snapshot"),
        (ObjectSite::CandidateCommitTree, "candidate"),
    ] {
        let fixture = Fixture::created(&format!("commit-tree-8dot3-base-{label}"));
        let canonical = strip_verbatim(fixture.base.canonicalize().expect("canonical base"));
        let base = short_spelling(&fixture.base);
        let private = short_spelling(&fixture.private);
        assert!(
            !base.as_os_str().eq_ignore_ascii_case(canonical.as_os_str()),
            "{label}: GetShortPathNameW answered {} for {}, which is its canonical spelling {} \
             but for ASCII case, so no component of it has an 8.3 alias and the case this test \
             exists for cannot be built on this volume; a pass would pin nothing \
             (`fsutil 8dot3name query <volume>` reports its setting)",
            base.display(),
            fixture.base.display(),
            canonical.display()
        );
        let manager = WorkspaceManager::derive(&base, &private, super::fixture::RUN_ID, "inc-1")
            .expect("derive the manager over the 8.3 spelling");
        assert_eq!(
            manager.base(),
            canonical.as_path(),
            "{label}: handed {}, derive must hold the canonical spelling",
            base.display()
        );

        let victim = victim_clone(&fixture, "victim-repo");
        let objects_before = all_objects(&victim);
        let error =
            exchange_the_base_at_a_commit_tree_funnel(&fixture, &manager, &base, site, &victim);
        let message = refusal_of(&error);
        assert!(
            !(message.contains("the managed base is not a real directory")
                && message.contains(&base.display().to_string())),
            "{label}: the fixture-spelling assertion holds for {}, so the refusal carries the \
             spelling derive was handed and this is not the case the test exists for: {message}",
            base.display()
        );
        assert_the_refusal_names_the_held_base(label, &manager, &error);
        assert_eq!(
            all_objects(&victim),
            objects_before,
            "{label}: no object was written into the repository the link named"
        );
    }
}

/// `path` as `GetShortPathNameW` spells it: each component that has an 8.3
/// alias by that alias, the rest as they are. A path with no alias on it comes
/// back unchanged rather than as an error, which is why the caller checks the
/// answer instead of trusting it.
#[cfg(windows)]
fn short_spelling(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};

    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a live NUL-terminated UTF-16 path that outlives the
    // call, and a null buffer of length zero is the documented way to ask for
    // the length the answer needs, terminator included.
    let needed = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    assert_ne!(
        needed,
        0,
        "GetShortPathNameW could not size the answer for {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
    let mut short = vec![0_u16; usize::try_from(needed).expect("a u32 fits a usize")];
    // SAFETY: the same live path, and `short` holds the `needed` writable
    // UTF-16 units the length argument says it does.
    let written = unsafe { GetShortPathNameW(wide.as_ptr(), short.as_mut_ptr(), needed) };
    assert!(
        written != 0 && written < needed,
        "GetShortPathNameW wrote {written} units of a {needed}-unit buffer for {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
    short.truncate(usize::try_from(written).expect("a u32 fits a usize"));
    PathBuf::from(std::ffi::OsString::from_wide(&short))
}

/// One substitution per Git repository-discovery path the table names for a
/// primitive, planted at the `Before` hook exactly as the walked cases are.
/// Generated from `every_primitive` and
/// [`WorkspaceManager::git_discovery_paths`], and the assertion is the
/// boundary [`GitWorkingDirectory`] states: the walk does **not** refuse
/// these paths. A path that moves under the walk fails here, and has to move
/// out of this half of the table with it.
///
/// The link is to a clone of the managed repository, so a primitive that
/// follows it fails or succeeds on a real repository rather than on rubble;
/// the assertion is about the refusal, and holds either way. `<slot>/.git` is
/// a file, and a symlink is what replaces a file, so those cases run on the
/// Unix legs and are counted as skipped on Windows.
#[test]
fn every_git_discovery_path_the_table_names_is_outside_the_walk() {
    let mut driven = 0_usize;
    let mut skipped = 0_usize;
    for primitive in every_primitive() {
        let count = SubstitutionCase::new(primitive).discovery_paths().len();
        for index in 0..count {
            let case = SubstitutionCase::new(primitive);
            let (target, _) = case.discovery_paths()[index].clone();
            let existing = fs::symlink_metadata(&target).ok().map(|m| m.file_type());
            let file_link = existing.is_some_and(|kind| kind.is_file());
            if file_link && cfg!(windows) {
                skipped += 1;
                continue;
            }
            let victim = victim_clone(&case.fixture, &format!("victim-{index}"));
            let mut hooks = SubstituteAtBefore {
                site: case.site,
                target: target.clone(),
                moved: case.fixture.root.join(format!("moved-away-{index}")),
                victim: victim.join(".git"),
                file_link,
            };

            if let Err(error) = case.run(&mut hooks) {
                let message = refusal_of(&error);
                assert!(
                    !(message.contains("symlink or reparse point")
                        && message.contains(&target.display().to_string())),
                    "{primitive:?}: the walk refused {}, which the table names as a path it \
                     does not cover: {message}",
                    target.display()
                );
            }
            driven += 1;
        }
    }
    // The pinned count: the managed base resolves to one path, the common
    // git dir, since that is what `<base>/.git` is; a slot checkout resolves
    // to two, its own `.git` and the common git dir. Three primitives name no
    // working directory, eight name the base alone (8), four a slot checkout
    // alone (8), and `VerifyWorktree` names both (2). The five `<slot>/.git`
    // paths are the file links, so they are the Windows skips.
    assert_eq!(
        (driven, skipped),
        if cfg!(windows) { (13, 5) } else { (18, 0) },
        "the table generated {driven} driven and {skipped} skipped cases; a working directory \
         added to or dropped from `Primitive::git_working_dirs` changes this number"
    );
}

/// The omission the table could not see: a primitive that acts through a Git
/// working directory the table does not name.
///
/// One cell per primitive and candidate directory. At the `Before` hook the
/// candidate's `.git` is renamed aside and replaced by [`NOT_A_REPOSITORY`],
/// so a Git child running there exits `128`; the table predicts the outcome
/// and the cell asserts it. A primitive that grows a Git child in a directory
/// `Primitive::git_working_dirs` does not name fails its "still succeeds"
/// cell, and one that stops running a child in a directory the table names
/// fails its "fails" cell.
///
/// **The managed base cannot be probed this way for a primitive that runs a
/// child in a slot checkout**, and those cells are skipped rather than
/// guessed: a linked worktree's git dir *is* `<base>/.git/worktrees/<name>`,
/// so renaming `<base>/.git` aside disables the slot's children too and the
/// probe cannot tell the two apart. Every other cell is driven.
#[test]
fn no_primitive_acts_through_a_git_working_directory_the_table_does_not_name() {
    let mut driven = 0_usize;
    let mut skipped = 0_usize;
    let mut absent = 0_usize;
    for primitive in every_primitive() {
        for candidate in Candidate::ALL {
            let case = SubstitutionCase::new(primitive);
            let sibling = case.sibling_checkout();
            let Some(target) = case.candidate_path(*candidate, sibling.as_deref()) else {
                absent += 1;
                continue;
            };
            let named = candidate.named_by(primitive);
            if *candidate == Candidate::ManagedBase
                && primitive
                    .git_working_dirs()
                    .contains(&GitWorkingDirectory::SlotCheckout)
            {
                skipped += 1;
                continue;
            }
            let mut hooks = PoisonAtBefore {
                site: case.site,
                target: target.clone(),
            };

            let outcome = case.run(&mut hooks);
            if named {
                assert!(
                    outcome.is_err(),
                    "{primitive:?}: the table names {candidate:?} as a working directory of its \
                     Git children, and a child cannot have run in {} with no repository there",
                    target.display()
                );
            } else {
                outcome.unwrap_or_else(|error| {
                    panic!(
                        "{primitive:?}: the table does not name {candidate:?}, so nothing this \
                         primitive does may depend on a repository at {}: {}",
                        target.display(),
                        refusal_of(&error)
                    )
                });
            }
            driven += 1;
        }
    }
    assert_eq!(
        (driven, skipped, absent),
        (78, 5, 13),
        "the matrix is sixteen primitives over {} candidates; a candidate or a working directory \
         added to or dropped from the table changes these numbers",
        Candidate::ALL.len()
    );
}

/// A directory a Git child of some funnel might run in: the two the table
/// names, and the ones it does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Candidate {
    /// [`GitWorkingDirectory::ManagedBase`].
    ManagedBase,
    /// [`GitWorkingDirectory::SlotCheckout`], the case's own slot.
    SlotCheckout,
    /// Another slot's checkout: named by no primitive, and the shape a new
    /// funnel is likeliest to reach for.
    SiblingCheckout,
    /// `tasks/`, the slot's parent.
    SlotParent,
    /// The execution root.
    ExecutionRoot,
    /// The authorized private root.
    PrivateRoot,
}

impl Candidate {
    const ALL: &'static [Self] = &[
        Self::ManagedBase,
        Self::SlotCheckout,
        Self::SiblingCheckout,
        Self::SlotParent,
        Self::ExecutionRoot,
        Self::PrivateRoot,
    ];

    /// Whether `primitive`'s table names this candidate as a working
    /// directory of its Git children.
    fn named_by(self, primitive: Primitive) -> bool {
        let named = primitive.git_working_dirs();
        match self {
            Self::ManagedBase => named.contains(&GitWorkingDirectory::ManagedBase),
            Self::SlotCheckout => named.contains(&GitWorkingDirectory::SlotCheckout),
            Self::SiblingCheckout | Self::SlotParent | Self::ExecutionRoot | Self::PrivateRoot => {
                false
            }
        }
    }
}

/// The hostile slot names, one per **mechanism** by which a name escapes
/// containment or changes a command's meaning.
///
/// Kept as a table with its mechanism named so that hostility is a
/// distinct-value count rather than a claim in prose: two entries that
/// escape the same way are one test, and the table's count is asserted in
/// `super`.
pub(super) const HOSTILE_SLOT_NAMES: &[(&str, &str)] = &[
    ("..", "the parent directory itself"),
    ("../escape", "traversal through a separator"),
    ("a/b", "a POSIX separator, so the name is two components"),
    ("a\\b", "a Windows separator, which POSIX-only checks miss"),
    (
        "-force",
        "a leading dash the Git commands would read as an option",
    ),
    ("", "empty, which collapses the path component away"),
    ("naïve", "non-ASCII, whose NFC/NFD forms are two names"),
    (
        ".",
        "the current directory, which aliases the namespace root",
    ),
];

/// The names of this module's `pub fn`s **spelt** `&self`, `slot: &Slot`, and
/// `-> Result<` — matched in the source rather than listed, and matched by
/// spelling rather than derived, which is the limit
/// `every_slot_taking_primitive_refuses_a_hostile_slot_name` states in full.
///
/// `slot_path` and `intent_path` are deliberately not in this set: they
/// return a `PathBuf` infallibly and are path arithmetic, which is why the
/// predicate is "returns a `Result`" rather than "mentions a `Slot`".
/// Associated constructors that do not take `&self` (such as
/// `IntentRecord::new`, which validates its own `Slot`) are likewise excluded
/// so the grid remains the set of `WorkspaceManager` primitives.
pub(super) fn slot_taking_fallible_primitives() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut seen_fns = 0_usize;
    for (_, source) in this_modules_sources() {
        let (file_names, file_seen) = slot_taking_fallible_primitives_in(&source);
        names.extend(file_names);
        seen_fns += file_seen;
    }
    // The domain, asserted rather than assumed: the scan read this module's
    // signatures and not nothing.
    assert!(
        seen_fns > 30,
        "the scan read this module's signatures rather than nothing: {seen_fns}"
    );
    names
}

/// The scan itself, over text rather than over a path, so
/// [`refs_and_intents::the_slot_primitive_scan_reads_code_and_never_prose`] can inject a
/// violation into it. Returns the names and how many `pub fn`s were examined.
pub(super) fn slot_taking_fallible_primitives_in(source: &str) -> (BTreeSet<String>, usize) {
    // **Comments and string literals blanked first** (§12: "a census of Rust
    // structure blanks comments and string … literals before counting"; and
    // `PR4-CENSUS-COMMENT-ORACLE`, the standing row for a census that counted
    // a doc comment). Every needle here is code — `pub fn`, `slot: &Slot`,
    // `-> Result<` — so a signature written inside a block comment or a raw
    // string is prose and not a method of this module. The blanker is
    // `crate::effects`', the one in the tree, which carries its own proof;
    // this census does not write a second (`PR5D-VISIBILITY-CHECK-DUPLICATED`
    // is the standing row for a parser written twice).
    let blanked = crate::effects::blank_comments_and_strings(source);
    let mut names = BTreeSet::new();
    let mut seen_fns = 0_usize;
    for chunk in blanked.split("\n    pub fn ").skip(1) {
        seen_fns += 1;
        let Some((signature, _)) = chunk.split_once('{') else {
            continue;
        };
        let Some(name) = signature.split(['(', '<']).next() else {
            continue;
        };
        if signature.contains("&self")
            && signature.contains("slot: &Slot")
            && signature.contains("-> Result<")
        {
            names.insert(name.to_owned());
        }
    }
    (names, seen_fns)
}

type SlotCall<'a> = Box<dyn Fn(&Slot) -> Result<(), UpstrokeError> + 'a>;

pub(super) fn slot_primitive_calls(fixture: &Fixture) -> Vec<(&'static str, SlotCall<'_>)> {
    let manager = &fixture.manager;
    // Only `Quiescence::AtBase` needs an owned copy of the fixture's HEAD.
    let head = &fixture.head;
    vec![
        (
            "write_intent",
            Box::new(move |slot| manager.write_intent(&mut NoHooks, slot)),
        ),
        (
            "remove_intent",
            Box::new(move |slot| manager.remove_intent(&mut NoHooks, slot)),
        ),
        (
            "add_worktree",
            Box::new(move |slot| manager.add_worktree(&mut NoHooks, slot, head).map(drop)),
        ),
        (
            "verify_worktree",
            Box::new(move |slot| {
                manager
                    .verify_worktree(&mut NoHooks, slot, &Quiescence::AtBase(head.clone()))
                    .map(drop)
            }),
        ),
        (
            "remove_worktree",
            Box::new(move |slot| manager.remove_worktree(&mut NoHooks, slot)),
        ),
        (
            "remove_worktree_proving",
            Box::new(move |slot| {
                manager
                    .remove_worktree_proving(&mut NoHooks, slot, WriterProof::NoWriterAlive)
                    .map(drop)
            }),
        ),
        (
            "candidate_stage",
            Box::new(move |slot| manager.candidate_stage(&mut NoHooks, slot, &[])),
        ),
        (
            "candidate_write_tree",
            Box::new(move |slot| manager.candidate_write_tree(&mut NoHooks, slot).map(drop)),
        ),
        (
            "proposal_cherry_pick",
            Box::new(move |slot| {
                manager
                    .proposal_cherry_pick(&mut NoHooks, slot, &fixture.side)
                    .map(drop)
            }),
        ),
        (
            "repair_materialize",
            Box::new(move |slot| {
                manager
                    .repair_materialize(&mut NoHooks, slot, &fixture.side)
                    .map(drop)
            }),
        ),
        (
            "changed_paths",
            Box::new(move |slot| manager.changed_paths(slot, head).map(drop)),
        ),
        (
            "changed_paths_pausing",
            Box::new(move |slot| {
                manager
                    .changed_paths_pausing(&mut NoHooks, slot, head)
                    .map(drop)
            }),
        ),
        (
            "candidate_diff",
            Box::new(move |slot| manager.candidate_diff(slot, head, head).map(drop)),
        ),
        (
            "proposal_state",
            Box::new(move |slot| manager.proposal_state(slot, head, &fixture.side).map(drop)),
        ),
        (
            "proposal_state_pausing",
            Box::new(move |slot| {
                manager
                    .proposal_state_pausing(&mut NoHooks, slot, head, &fixture.side)
                    .map(drop)
            }),
        ),
        (
            "unresolved_conflicts",
            Box::new(move |slot| manager.unresolved_conflicts(slot).map(drop)),
        ),
        (
            "resolution_manifest",
            Box::new(move |slot| manager.resolution_manifest(slot).map(drop)),
        ),
        (
            "resolved_conflicts",
            Box::new(move |slot| manager.resolved_conflicts(slot).map(drop)),
        ),
        (
            "kept_instances",
            Box::new(move |slot| manager.kept_instances(&mut NoHooks, slot).map(drop)),
        ),
    ]
}
