#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn classify(site: EffectSiteId, target: &ResidueTarget<'_>) -> ObjectResidue {
    classify_object_residue(site, target).expect("the classifier answers")
}

/// [`SampledChild::command`] runs the program it is given, on every
/// platform: a spawn that went back to `Command::new("git")` fails here.
#[test]
fn sampled_git_child_runs_the_program_it_is_given() {
    let program = Path::new("sampler-probe-real-git");
    let command = SampledChild::command(program, Path::new("."), &["status".to_string()]);
    assert_eq!(command.get_program(), program.as_os_str());
}

/// The MSYS2 environment directories Git for Windows installs its real git
/// under, any of which can be the `<prefix>` of `git --exec-path`.
const MINGW_PREFIXES: [&str; 4] = ["mingw64", "ucrt64", "clangarm64", "mingw32"];

/// Whether `program` is Git for Windows' real git, `<MinGW prefix>\bin\git.exe`,
/// rather than a launcher. It splits on both `\` and `/` itself, not through
/// [`Path`]'s separator, so a Windows path reads the same on every platform and
/// the mixed separators `git --exec-path` leads to are accepted.
///
/// It decides on the path's encoded bytes, not on a lossy string:
/// `standards/08_standards_filesystems_persistence_paths.md` allows those for
/// diagnostics only, and this is an identity decision. Both separators are
/// ASCII, and an ASCII byte in an encoded `OsStr` is always that character, so
/// splitting the bytes at them splits the path. `git.exe` and `bin` must match
/// exactly; the prefix matches without regard to ASCII case.
pub(super) fn is_mingw_real_git(program: &Path) -> bool {
    let mut components = program
        .as_os_str()
        .as_encoded_bytes()
        .rsplit(|&byte| byte == b'\\' || byte == b'/')
        .filter(|part| !part.is_empty());
    components.next() == Some(b"git.exe".as_slice())
        && components.next() == Some(b"bin".as_slice())
        && components.next().is_some_and(|prefix| {
            MINGW_PREFIXES
                .iter()
                .any(|mingw| prefix.eq_ignore_ascii_case(mingw.as_bytes()))
        })
}

/// Whether the census sampler may run `program` as its git, on a Windows host
/// when `windows` is set: there only Git for Windows' real git
/// ([`is_mingw_real_git`]) may be sampled, because killing a launcher leaves the
/// real git running (`PR249-KILL-SAMPLER-WINDOWS-WRAPPER`). Elsewhere any
/// program may. [`SampledChild::program`] asserts this with `cfg!(windows)`;
/// taking the host as an argument lets a test ask about a Windows host on every
/// platform.
pub(super) fn may_sample_as_git(program: &Path, windows: bool) -> bool {
    !windows || is_mingw_real_git(program)
}

/// [`SampledChild::spawn`] runs [`SampledChild::program`], on every platform:
/// the child records the program its own `Command` spawned, and that is the
/// program `program()` answers. On Windows it must also be the real git.
///
/// What this cannot show is stated here. Off Windows, `program()` is `git` by
/// name. A spawn that ran `git` by name instead would look the same there, so
/// only a Windows run can catch that edit. Where git resolves, nothing shows
/// that `program()` consults the decision. Where it does not resolve, both
/// Windows-side tests fail on the same predicate: this one and
/// `sampled_git_child_runs_the_resolved_real_git_on_windows`. A real git
/// outside the four MinGW prefixes is refused.
#[test]
fn sampled_git_child_spawn_runs_the_sampled_program() {
    let tree = scratch("sampled-git-spawn");
    let mut child = SampledChild::spawn(tree.path(), &["--version".to_string()]);
    let status = child.wait().expect("reap the sampled git child");
    assert!(
        status.success(),
        "{:?} --version ended {status:?}",
        child.spawned_program
    );
    assert_eq!(child.spawned_program, SampledChild::program());
    if cfg!(windows) {
        assert!(
            is_mingw_real_git(&child.spawned_program),
            "the census sampler spawned {:?}, not the real git",
            child.spawned_program
        );
    }
}

/// [`SampledChild::program`] is [`super::fixture::sampled_git`]'s: on
/// Windows the real `<MinGW prefix>\bin\git.exe` (`mingw64`, or `ucrt64` on
/// newer images), and `git` by name elsewhere.
#[test]
fn sampled_git_child_runs_the_resolved_real_git_on_windows() {
    let program = SampledChild::program();
    assert_eq!(program, super::fixture::sampled_git());
    if cfg!(windows) {
        // The MinGW prefix varies by Git for Windows build (CI's hosted image used `ucrt64`);
        // `cmd\git.exe` and the Git root's `bin\git.exe` are launchers and fail this check.
        assert!(
            is_mingw_real_git(program),
            "the census sampler runs {program:?}, not the real git"
        );
    } else {
        assert_eq!(program, Path::new("git"));
    }
}

/// A sampled git's own children die with its kill, on every platform: git
/// runs an alias whose shell writes `started`, then waits on its stdin, then
/// writes `late`; once `started` exists the child is killed, its stdin is
/// then closed, and after the wait `late` does not exist. On Unix the
/// process-group kill passes it and a kill of the direct child alone
/// (`Child::kill`) fails it, because the surviving shell reads end-of-file
/// and writes `late` before the group empties, and the wait awaits that; on
/// Windows it is what shows the job's kill reaches what git started.
///
/// The alias holds no quote of its own: bare words, `;` and `>` mean the
/// same to Git for Windows' `sh` and to a Unix `sh`, and an argument with no
/// quote in it passes through Windows' command line back to git unchanged.
#[test]
fn a_sampled_childs_own_children_die_with_its_kill() {
    let tree = scratch("sampled-git-own-children");
    let repository = tree.path();
    git(repository, &["init", "-q"]);
    let started = repository.join("started");
    let late = repository.join("late");
    let mut command = SampledChild::command(
        SampledChild::program(),
        repository,
        &[
            "-c".to_owned(),
            "alias.hold=!echo started > started; read hold; echo late > late".to_owned(),
            "hold".to_owned(),
        ],
    );
    command.stdin(Stdio::piped());
    let mut child = SampledChild::spawn_command(command);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut seen = started.exists();
    while !seen && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        seen = started.exists();
    }
    // Killed and reaped whether or not the shell got going, so a failure
    // below leaves nothing running. Its stdin is closed between the two: a
    // shell the kill missed reads end-of-file there and writes `late`, and
    // the wait does not end until every process git started is gone.
    let killed = child.kill();
    drop(child.child.stdin.take());
    let status = child.wait().expect("reap the sampled git child");
    assert!(
        seen,
        "the alias's shell never wrote {} within 60 s; git ended {status:?}",
        started.display()
    );
    assert!(
        !late.exists(),
        "{} exists: a process the sampled git started outlived its kill (the kill answered \
         {killed:?})",
        late.display()
    );
    assert_eq!(
        launch_end(&status),
        LaunchEnd::Killed,
        "the sampled git ended {status:?}, not by the kill (the kill answered {killed:?})"
    );
}

/// One site's sampling run: the packet's record, and the per-sample
/// observations it was tallied from.
///
/// The two are carried separately because the record alone cannot be
/// checked (`PR5-CONF-004`). `histogram.internal += 1` → `histogram.none +=
/// 1` survived the whole suite: which bucket a sample lands in is a race, so
/// no assertion on the *counts* can catch a swapped arm, and the only
/// available oracle is the classifier's own answers, tallied a second time
/// by something that is not the code under test.
pub(super) struct SamplingRun {
    pub(super) record: SamplingRecord,
    /// The timescale the kill ladder was cut from, and whether it was measured
    /// on this machine or replayed from `UPSTROKE_RESIDUE_BUDGET_US`. This is the
    /// only variance a replay can pin -- see [`measure_budget`] -- so it is the
    /// most a recorded run can offer. It is not *all* the variance: actual
    /// firing times, Git's progress, cache state and scheduling still differ, so
    /// a replay reproduces the nominal ladder rather than the original run.
    pub(super) budget: std::time::Duration,
    pub(super) replayed: bool,
    /// What `classify_object_residue` answered for each sample, in order.
    /// `None` is a sample it could not classify at all.
    pub(super) observed: Vec<Option<ObjectResidue>>,
    /// What the classifier said when it *refused* a sample, one line each.
    ///
    /// A refusal and an unclassifiable residue both arrive in `observed` as
    /// `None`, and the assertion they fail is worded for the second of them.
    /// The words that tell the two apart are here, so a red run says which it
    /// met instead of naming only the one it probably did not. Each is
    /// followed by that sample's [`report_sample`].
    pub(super) refusals: Vec<String>,
    /// The [`report_sample`] of each sample whose recovery ran and left its
    /// slot or registration behind (`record.recovered` false), taken before
    /// the recovery ran, one entry each.
    pub(super) unrecovered: Vec<String>,
}

/// Tally per-sample observations into the packet's histogram.
///
/// The single place the mapping from class to bucket is written, so the test
/// can check it against an independent tally of the same list.
pub(super) fn tally(observed: &[Option<ObjectResidue>]) -> (ClassHistogram, u32) {
    let mut histogram = ClassHistogram::default();
    let mut unclassified = 0;
    for sample in observed {
        match sample {
            Some(ObjectResidue::None) => histogram.none += 1,
            Some(ObjectResidue::Internal) => histogram.internal += 1,
            Some(ObjectResidue::After) => histogram.after += 1,
            None => unclassified += 1,
        }
    }
    (histogram, unclassified)
}

/// No sampled funnel builds a Git argument from a literal (Fable's
/// `PR5-CONF-004`).
///
/// Sharing the lists makes the *transcription* impossible.
/// `command_internal_sub_effects` (ii) says the sampled child is "the Git
/// child of the site", and a child spawned with a different argv is a
/// different child however faithful the list is. The two axes are the *shared
/// list* and the *call site that uses it*: sharing covers the first, and only
/// reading the call sites can see the second.
///
/// # This is a tripwire, not a guarantee, and it says so
///
/// **Every claim this census used to make has been withdrawn**, over three
/// frontier passes that each walked around it a different way (PR #136,
/// findings `PR136-P3-SAMPLED-ARGV-CENSUS-IS-FAIL-OPEN`,
/// `PR136-PASS2-P1-CENSUS-EXTENT-FORGED-BY-A-LITERAL` and
/// `PR136-PASS3-P1-CENSUS-EXTENT-FORGED-BY-A-DECOY`). A census over source
/// text cannot hold a behaviour claim, and this one has now been shown not to
/// three times:
///
/// * a sibling spelling: `argv.push("--ignore-errors".into())` adds a fixed
///   Git argument and moves neither `OsString::from` count;
/// * a false boundary: a raw string holding a line of four spaces and a brace
///   ended the body early, so the declared counts were satisfied by what was
///   injected before the cut;
/// * a decoy: the scan takes the **first global** `.find` of the signature and
///   never proves the match is in `impl WorkspaceManager`, so an earlier
///   method of that name with an empty body on another type absorbs it while
///   the real one grows an argument.
///
/// The first two are closed — literals are counted, the extent comes from the
/// blanked text. **The third is not, and no third repair is being attempted**:
/// two passes produced two forgeries, and a third piece of machinery in the
/// same place is what this pull request stopped doing.
///
/// So what it asserts is exactly this and nothing more: **these four funnel
/// bodies contain no inline literal Git argument, and hold the declared number
/// of literals and `OsString::from` arguments, today.** It is a tripwire that
/// catches a careless edit. It does not establish that the sampled child runs
/// the funnel's argv, and **§12's domain-boundary requirement is unmet here**,
/// which the row records rather than this doc pretending otherwise. The
/// structural version — comparing what the funnel passes against what
/// `sampled_command` passes, as values at run time — needs a seam in the
/// parent's argv construction and is a deferred row.
#[test]
fn no_sampled_funnel_builds_its_argv_from_a_literal() {
    // (file, function, how many `OsString::from(<expression>)` arguments it adds
    // beyond its shared list, how many string literals its body holds at all,
    // and what those literals are).
    const SAMPLED: &[(&str, &str, usize, usize, &str)] = &[
        (
            "src/workspace_manager/worktree_ops.rs",
            "pub fn add_worktree(",
            1,
            1,
            "the commit is the dynamic argument, the path is a PathBuf; the one literal is \
             the `operation: \"create\"` field of a Filesystem error, not a Git argument",
        ),
        (
            "src/workspace_manager/objects.rs",
            "pub fn candidate_stage(",
            2,
            0,
            "two dynamic arguments and no literal: `CANDIDATE_STAGE_MANIFEST_EXCLUSION` \
             completed by the manifest's spelling, appended to the shared list only when an \
             untracked, unignored regular file holds the manifest's name (`manifest_name`), \
             which the sampler's populated worktree never does, so its child runs the list \
             bare as the funnel does there; and `CANDIDATE_STAGE_MANIFEST_CLEAN_PATHSPEC` \
             completed the same way, the argument of the separate `clean` child that removes \
             the worker's manifest; the declared-resolution children it runs before the \
             sampled `add -A` take their argv from `DeclaredResolution::argv`, whose fixed \
             words are `RESOLUTION_ADD_ARGV` and `RESOLUTION_RM_ARGV`, or for a deletion behind \
             a link from `resolution_argv`, whose fixed words are `RESOLUTION_RM_CACHED_ARGV`",
        ),
        (
            "src/workspace_manager/objects.rs",
            "pub fn candidate_write_tree(",
            0,
            1,
            "no dynamic argument; the one literal is the name closure 1's check before the \
             write gives the read in its refusal (`answered_whole`, the external-prune \
             follow-up), not a Git argument",
        ),
        (
            "src/workspace_manager/objects.rs",
            "pub fn proposal_cherry_pick(",
            1,
            2,
            "the commit to pick is the dynamic argument; the two literals are the argv of a \
             SECOND, unsampled Git child, `git rev-parse HEAD`, which this funnel runs after \
             the pick to read the proposal commit",
        ),
    ];
    // CRLF normalized first: the Windows legs check this tree out with it,
    // and `find("\n    }\n")` does not match `\r\n    }\r\n`. Measured — this
    // census passed on Linux and panicked "the function ends" on the guest.
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (file, signature, dynamic, literal, what) in SAMPLED {
        let source = fs::read_to_string(manifest_dir.join(file))
            .expect("the funnel module's source")
            .replace("\r\n", "\n");
        let counts = sampled_argv_counts(&source, signature);
        assert_eq!(
            counts.from_literal, 0,
            "`{signature}` builds {} Git argument(s) from a string literal; every fixed \
                 argument belongs in the shared list the kill sampler reads, or the sampler \
                 stops running the command the funnel runs",
            counts.from_literal
        );
        assert_eq!(
            counts.dynamic, *dynamic,
            "`{signature}` adds {} dynamic Git argument(s), not {dynamic} ({what}); if that \
                 is deliberate, `sampled_command` needs the same one",
            counts.dynamic
        );
        // The literal count, which is what the two above do not see (PR #136
        // pass 1, finding 3): `"--ignore-errors".into()` is a fixed Git
        // argument beside the shared list and moves neither of them. Every
        // literal a body holds is declared, so growing one — for an argument
        // or for anything else — is a number that stops matching rather than
        // a change nobody reads.
        assert_eq!(
            counts.literals, *literal,
            "`{signature}` holds {} string literal(s), not {literal} ({what}); a literal \
                 added here may be a Git argument the kill sampler does not run",
            counts.literals
        );
    }
}

/// How many `OsString::from("…")` and how many `OsString::from(…)` the body of
/// `signature` holds, in that order.
///
/// **Comments blanked, string literals kept.** The needle lives *inside* a
/// literal — `OsString::from("` ends in the literal's own opening quote — so
/// the sibling blanker, which blanks a literal including its quotes, would
/// search for bytes the haystack can no longer contain; `blank_comments`' own
/// documentation says exactly that, which is why there are two of them.
/// Blanking at all is §12 and `PR4-CENSUS-COMMENT-ORACLE`: a census that
/// counts a comment counts prose, and a funnel body is where a comment about
/// `OsString::from(` is most likely to be written.
///
/// Takes the source as text so
/// [`residue_and_locks::the_sampled_argv_census_counts_code_and_never_comments`] can drive it
/// against an injected violation.
pub(super) fn sampled_argv_counts(source: &str, signature: &str) -> SampledArgvCounts {
    // **The extent is found structurally, the counting is not** (PR #136
    // pass 2, finding 1). The needles live inside string literals, so the
    // counting text must keep them — and a text that keeps its literals can
    // carry a *false function boundary*: a raw string holding a line of four
    // spaces and a brace ends the body early, and the census then reads a
    // truncated function while its declared numbers are satisfied by whatever
    // was injected before the cut. The reviewer's reproduction added a Git
    // argument and a boundary together and stayed green.
    //
    // So the boundary comes from `blank_comments_and_strings`, where no
    // literal survives to forge one, and the counting from `blank_comments`
    // over the same byte range. The first blanker replaces each blanked byte
    // with a space rather than deleting it, so one range indexes both texts —
    // that is the property this depends on, and it is that function's, tested
    // there.
    let structural = crate::effects::blank_comments_and_strings(source);
    let at = structural
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` is no longer in this file"));
    let start = at + signature.len();
    let end = start
        + structural[start..]
            .find("\n    }\n")
            .expect("the function ends");
    let body = crate::effects::blank_comments(&source[start..end]);
    let bytes = body.as_bytes();
    let mut literals = 0_usize;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            literals += 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
        }
        i += 1;
    }
    SampledArgvCounts {
        from_literal: body.matches("OsString::from(\"").count(),
        dynamic: body.matches("OsString::from(").count(),
        literals,
    }
}

/// What [`sampled_argv_counts`] found in one funnel body.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SampledArgvCounts {
    /// `OsString::from("…")` — a fixed Git argument spelt inline.
    pub(super) from_literal: usize,
    /// `OsString::from(…)` of any kind, fixed or dynamic.
    pub(super) dynamic: usize,
    /// **Every** string literal in the body, whatever it is for.
    ///
    /// The two counts above match two exact spellings, and a census over
    /// source text is satisfied by any sibling spelling — PR #136 pass 1,
    /// finding 3, with the reproduction `"--ignore-errors".into()`, which adds
    /// a fixed Git argument beside the shared list while leaving both of them
    /// unchanged. This count is not fooled by that one, because the argument
    /// is still a literal. It is fooled by a `const`, a variable or a call,
    /// which is why the claim this census carries is narrowed to what it can
    /// actually support and the structural version is a deferred row.
    pub(super) literals: usize,
}

pub(super) fn sample_slot(site: EffectSiteId, fixture: &Fixture, run: u32) -> Slot {
    match site {
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => Slot::Staging {
            sequence: u64::from(run),
        },
        _ => fixture.task("alpha", run),
    }
}

/// The exact command the site's funnel runs, and where it runs it.
pub(super) fn sampled_command(
    site: EffectSiteId,
    fixture: &Fixture,
    slot: &Slot,
) -> (Vec<String>, PathBuf) {
    let path = fixture.manager.slot_path(slot);
    // Read from the funnel's own lists rather than transcribed from them
    // (Fable's `PR5-CONF-004`): the transcription was faithful and nothing
    // kept it so, and a funnel that grew a flag would leave the sampler
    // sampling a stale command with every assertion here still green.
    let fixed = |argv: &[&str]| -> Vec<String> { argv.iter().map(|a| (*a).to_owned()).collect() };
    match site {
        EffectSiteId::Object(ObjectSite::CandidateStage) => {
            (fixed(&WorkspaceManager::CANDIDATE_STAGE_ARGV), path)
        }
        EffectSiteId::Object(ObjectSite::CandidateWriteTree) => {
            (fixed(&WorkspaceManager::CANDIDATE_WRITE_TREE_ARGV), path)
        }
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => {
            let mut argv = fixed(&WorkspaceManager::PROPOSAL_CHERRY_PICK_ARGV);
            argv.push(fixture.side.clone());
            (argv, path)
        }
        EffectSiteId::Worktree(WorktreeSite::Add) => {
            let mut argv = fixed(&WorkspaceManager::WORKTREE_ADD_ARGV);
            argv.push(path.to_string_lossy().into_owned());
            argv.push(fixture.head.clone());
            (argv, fixture.base.clone())
        }
        other => panic!("`{other}` is not one of the four commands the contract samples"),
    }
}

/// How long the same command takes when nothing kills it.
///
/// Measured in a **probe slot of its own**, which is then removed. The
/// first draft measured it in the very worktree the next sample would kill
/// in, and the probe therefore *performed* the command first: `write-tree`
/// found a valid cache-tree and every one of its eight samples classified
/// `None`, which read as a stable histogram and was an artefact of the
/// fixture. A probe that mutates the state under test is the
/// "environment assumption in a test" class this project has recorded.
pub(super) fn measure_budget(site: EffectSiteId, fixture: &Fixture) -> std::time::Duration {
    let probe = match site {
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => Slot::Staging { sequence: 9_999 },
        _ => fixture.task("probe", 9_999),
    };
    fixture
        .manager
        .write_intent(&mut NoHooks, &probe)
        .expect("probe intent");
    let path = fixture.manager.slot_path(&probe);
    let elapsed = if site == EffectSiteId::Worktree(WorktreeSite::Add) {
        let (args, cwd) = sampled_command(site, fixture, &probe);
        let start = std::time::Instant::now();
        let output = git_out(&cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(output.status.success(), "the probe must really run");
        start.elapsed()
    } else {
        fixture
            .manager
            .add_worktree(&mut NoHooks, &probe, &fixture.head)
            .expect("probe worktree");
        populate_for_sampling(site, &path);
        let (args, cwd) = sampled_command(site, fixture, &probe);
        let start = std::time::Instant::now();
        let output = git_out(&cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(
            output.status.success(),
            "the probe must really run: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        start.elapsed()
    };
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &probe)
        .expect("remove the probe");
    fixture
        .manager
        .remove_intent(&mut NoHooks, &probe)
        .expect("remove the probe intent");
    elapsed.max(std::time::Duration::from_micros(200))
}

/// A recorded timescale to replay instead of measuring one.
///
/// **There is no random number generator in this sampler and nothing to seed.**
/// The kill ladder is a fixed set of fractions — `(run + 1) / (SAMPLING_N + 1)` —
/// of a single duration, and that duration is how long one real `git` took on
/// this machine at this moment. Load, page cache and disk move it; the fractions
/// never move. So the measured budget is the only variance a replay can pin,
/// and pinning it is the nearest thing to a reproducible failure available here
/// -- the ladder becomes identical, though the firing times it produces and
/// Git's own progress against them still vary run to run.
///
/// A fixed default would be worse than the status quo: the point of re-measuring
/// on every run is that the ladder lands in different places on different
/// machines, which is how a sampler with `SAMPLING_N = 8` covers more than eight
/// kill points over its lifetime. The measurement stays; it is merely recorded,
/// and overridable when replaying one specific red run.
/// The sites this sampler drives, and therefore the only sites a replay spec
/// may name.
///
/// Shared with [`parse_budget_spec`] so the two cannot disagree. Validating
/// against the whole `EffectSiteId` registry was not enough: it accepted
/// `Object.CandidateCommitTree` — a real site nothing here samples — whereupon
/// every site fell through to a fresh measurement and the run reported success
/// having replayed nothing. That is the same fail-open the strictness was added
/// to remove, wearing a name that passes validation.
pub(super) const SAMPLED_SITES: [EffectSiteId; 4] = [
    EffectSiteId::Object(ObjectSite::CandidateStage),
    EffectSiteId::Object(ObjectSite::CandidateWriteTree),
    EffectSiteId::Object(ObjectSite::ProposalCherryPick),
    EffectSiteId::Worktree(WorktreeSite::Add),
];

/// Why a `UPSTROKE_RESIDUE_BUDGET_US` spec was refused.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum BudgetSpecError {
    /// An entry with no `=`.
    Malformed(String),
    /// A site name no `EffectSiteId` answers to. Almost always a typo — and a
    /// typo is **indistinguishable from "leave this site to measure"** unless
    /// every entry is validated, which is why this is an error rather than a
    /// miss.
    UnknownSite(String),
    /// A real site that this sampler never drives. Distinct from
    /// [`Self::UnknownSite`] because the fix is different: the name is spelled
    /// correctly and simply cannot be replayed, which the message should say
    /// rather than claiming it does not exist.
    NotSampled(String),
    /// A value that is not a positive whole number of microseconds.
    NotAPositiveInteger(String),
    /// A value past [`MAX_REPLAY_BUDGET_US`].
    AboveCeiling { site: String, micros: u64 },
    /// The same site named twice, where which one wins would depend on order.
    Duplicate(String),
}

/// The largest replay budget a spec may ask for.
///
/// Four sites each wait out a ladder summing to about four budgets, so the
/// whole sampling costs roughly `16 x budget`. At five seconds that is 80
/// seconds of waiting — generous, since red runs recorded budgets of
/// 827.468 ms (`Object.CandidateStage`, hosted macOS, 2026-11-27, run
/// 46020861627, job 140579863888) and, at the same site, 785.585 ms
/// (2026-11-24, run 45479941648), and bounded, which unbounded input was
/// not: `u64::MAX` parsed happily and asked its first rung to sleep about
/// 64,949 years, ending only at CI's job timeout.
pub(super) const MAX_REPLAY_BUDGET_US: u64 = 5_000_000;

/// Parse a replay spec, validating **every** entry, and return the budget for
/// `site` if the spec names it.
///
/// Takes the spec as an argument rather than reading the environment, so it can
/// be unit tested without mutating process-global state that parallel tests
/// share. [`replayed_budget`] does the environment read at the edge.
pub(super) fn parse_budget_spec(
    raw: &str,
    site: EffectSiteId,
) -> Result<Option<std::time::Duration>, BudgetSpecError> {
    let mut found = None;
    let mut seen: Vec<String> = Vec::new();
    for entry in raw
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let (name, micros) = entry
            .split_once('=')
            .ok_or_else(|| BudgetSpecError::Malformed(entry.to_owned()))?;
        let (name, micros) = (name.trim(), micros.trim());
        // Validated against the real site registry, not a list of the four this
        // test samples, so a name that is merely misspelled is caught the same
        // way as one that does not exist at all.
        let named = EffectSiteId::from_name(name)
            .map_err(|_| BudgetSpecError::UnknownSite(name.to_owned()))?;
        if !SAMPLED_SITES.contains(&named) {
            return Err(BudgetSpecError::NotSampled(name.to_owned()));
        }
        if seen.iter().any(|already| already == name) {
            return Err(BudgetSpecError::Duplicate(name.to_owned()));
        }
        seen.push(name.to_owned());
        let value = micros
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| BudgetSpecError::NotAPositiveInteger(entry.to_owned()))?;
        if value > MAX_REPLAY_BUDGET_US {
            return Err(BudgetSpecError::AboveCeiling {
                site: name.to_owned(),
                micros: value,
            });
        }
        if named == site {
            found = Some(std::time::Duration::from_micros(value));
        }
    }
    Ok(found)
}

/// Decide a replay from what the environment gave us.
///
/// Takes the [`std::env::var`] result rather than reading it, so the three
/// cases can be tested without mutating process-global state that parallel
/// tests share. The distinction matters: `var` reports **`NotPresent` and
/// `NotUnicode` as different errors**, and collapsing them made a spec that
/// was present but not valid UTF-8 look exactly like no spec at all — every
/// site measuring fresh while the adjacent promise says an unhonourable spec
/// is refused.
pub(super) fn budget_from_var(
    var: Result<String, std::env::VarError>,
    site: EffectSiteId,
) -> Option<std::time::Duration> {
    let raw = match var {
        Ok(raw) => raw,
        Err(std::env::VarError::NotPresent) => return None,
        Err(std::env::VarError::NotUnicode(raw)) => panic!(
            "UPSTROKE_RESIDUE_BUDGET_US is set but is not valid UTF-8 ({raw:?}), so it \
                 cannot be parsed. It will not be treated as unset."
        ),
    };
    match parse_budget_spec(&raw, site) {
        Ok(found) => found,
        Err(error) => panic!(
            "UPSTROKE_RESIDUE_BUDGET_US is not a spec this run can honour: {error:?}. \
                 Fix the spec or unset it; it will not be silently ignored."
        ),
    }
}

/// The environment read itself, kept to one line so nothing but the read is
/// untestable.
pub(super) fn replayed_budget(site: EffectSiteId) -> Option<std::time::Duration> {
    budget_from_var(std::env::var("UPSTROKE_RESIDUE_BUDGET_US"), site)
}

/// How one sampled Git child ended.
///
/// The wait status is the **only** thing in this harness that the kill
/// changes, so it is the only place the kill can be observed. Everything
/// else — the spawn, the argv, the residue, its class, the recovery, the
/// evidence file — is identical whether the child was killed or ran to its
/// own end, which is exactly why `PR5-R4-001` could delete `child.kill()`
/// and keep the suite green on both platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LaunchEnd {
    /// The status carries this platform's signature of [`Child::kill`].
    ///
    /// [`Child::kill`]: std::process::Child::kill
    Killed,
    /// The child reached its own **successful** exit before the kill
    /// landed. Legal — the delay ladder deliberately reaches past the end
    /// of a fast run — and the reason the kill floor is asserted over the
    /// sampling as a whole rather than per sample.
    Completed,
    /// Neither: the sampled command failed on its own. Then what the
    /// classifier saw is the *fixture's* residue, not the kill's, and no
    /// count of kills over these samples means anything.
    Failed(Option<i32>),
}

/// Read a [`LaunchEnd`] off a wait status.
///
/// The signature is a **value** per platform, not the property
/// `!status.success()`: a command that merely failed also fails to succeed,
/// and reading that as a kill is how a kill-count keeps counting after the
/// kill is gone. The third arm exists so that such a command reddens the
/// suite instead of being miscounted.
pub(super) fn launch_end(status: &std::process::ExitStatus) -> LaunchEnd {
    // The fingerprint is `fixture::died_by_kill`, not a second copy of it.
    // `tests.rs` carried its own per-platform arms, byte-for-byte the ones in
    // `fixture.rs`, and `src/engine/topology/attempt/tests.rs` reads the
    // shared one: two spellings of one platform fact drift apart at whichever
    // of them a new platform is taught first, and the half that is not taught
    // goes on counting kills after the kill is gone.
    if died_by_kill(status) {
        LaunchEnd::Killed
    } else if status.success() {
        LaunchEnd::Completed
    } else {
        LaunchEnd::Failed(status.code())
    }
}

/// One Git child the sampler launched: what it ran, which rung of the delay
/// ladder its kill was **aimed at**, when a kill actually **fired** at it,
/// and how it ended.
///
/// `after` and `fired` are two different things, and `PR5-R5-001` is the
/// difference. `after` is the caller's parameter: it is recorded whatever
/// the sampler does with it, so a ladder of `after`s is a ladder of
/// *intentions* and stays a perfect one after the wait that realizes it is
/// deleted. `fired` is the clock, read inside [`SampledChild::kill`]: it
/// exists only if a kill ran at this child, and it moves when the wait
/// before the kill does.
///
/// `Clone` because [`kill_git_child`] hands the sample that launched the
/// child the same record it logs ([`sampling_rungs_and_reports::SampleKill`]):
/// the report of a failed sample reads that, not the shared log by position.
#[derive(Clone)]
pub(super) struct SampledLaunch {
    pub(super) argv: Vec<String>,
    pub(super) after: std::time::Duration,
    pub(super) fired: Option<std::time::Duration>,
    /// What [`SampledChild::kill`] answered, when it answered an error.
    ///
    /// **`fired` says a kill ran at this child; it does not say the kill
    /// worked** (PR #136 pass 1, finding 4). The result was discarded at the
    /// call site with `let _ =`, so a shape whose kills all *failed* while its
    /// children exited normally passed its per-shape checks — every child was
    /// fired at, none was `Failed` — and another shape's successful kills
    /// satisfied the one global floor. The suite could then certify killing all
    /// four command shapes with one of them never killed. §7 asks a discard to
    /// be best-effort with a defined failure path, and **the path is
    /// observability, not an assertion**: the value is recorded here and
    /// printed beside the per-shape counts. Pass 3 showed why it cannot be
    /// asserted on — see the note at that printing in `tests.rs`.
    pub(super) kill_error: Option<String>,
    pub(super) end: LaunchEnd,
    /// How long after the child's reap every process it started was gone
    /// ([`SampledChild::wait`]): on Unix its whole process group
    /// (`fixture::await_group_end`), on Windows its job, once the job's
    /// active process count read 0.
    pub(super) group_ended: std::time::Duration,
}

/// Every Git child the sampler actually launched, in order.
///
/// The independent observer of *launches and of their kills*.
/// `command_internal_sub_effects` freezes N per site and
/// `slice_contract.proof_tests[8]` names four commands, and both are claims
/// about what was spawned — while every assertion in the sampling test is
/// over `run.observed`, the list the loop **pushes to**, and over the
/// residues that list classifies into. Nothing counted a spawn. A run that
/// skipped one kill and pushed its observation anyway satisfied the length
/// assertion, the histogram total and the serialized `sampling_n` alike;
/// and a site that spawned another site's command left every count, class
/// and evidence record identical, because any Git child that leaves a
/// classifiable residue in the slot satisfies them all. Both were measured
/// surviving the whole suite.
///
/// Counting launches is only the first half, and `PR5-R4-001` is the
/// second: both live passages say the child is **killed**, and with
/// `child.kill()` deleted the sampler still spawned 4 × N children, still
/// classified a legal residue from each, still recovered and still wrote
/// the histogram — of *completion* residue, filed under the kill's name.
/// So each entry also carries how its child ended and at which rung of the
/// ladder the kill fired.
///
/// It has to be collected **here** and not at the call site: the edit that
/// drops a kill skips the call, so an observer beside the call would still
/// run and would count a launch that never happened.
///
/// Round 5 stopped one level short of that same rule, and `PR5-R5-001` and
/// `PR5-R5-002` are what it cost. Inside this function the *launch* is
/// observed and the *kill* was not: the parameter the kill was aimed at was
/// recorded beside the call, so deleting the wait left the record intact,
/// and the record was pushed after `wait()` for every child, so skipping the
/// kill for one of the four commands left the record intact too. The kill's
/// own record therefore has to be collected inside the kill, which is what
/// [`SampledChild`] is for.
pub(super) static SAMPLED_LAUNCHES: std::sync::Mutex<Vec<SampledLaunch>> =
    std::sync::Mutex::new(Vec::new());
