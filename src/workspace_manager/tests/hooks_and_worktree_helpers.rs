#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// An integration ref at the fixture's head, beside a sibling task whose
/// registration is torn the way a killed `git worktree add` leaves it, so the
/// publishability re-check's list fails until something mends it. Returns the
/// ref's name and the registration's administrative directory.
pub(super) fn an_integration_ref_beside_a_torn_registration(
    fixture: &Fixture,
) -> (&'static str, PathBuf) {
    let name = "refs/upstroke/runs/run-1/integration";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            name,
            &fixture.head,
        )
        .expect("create");
    let sibling = fixture.add_task(&mut NoHooks, "sibling", 1);
    let admin = tear_registration(&fixture.manager, &fixture.manager.slot_path(&sibling));
    (name, admin)
}

/// One function of this module's production code, as the hooks-routing census
/// reads it: whether its signature takes hooks, whether its body names a wait
/// that sleeps by default, and the names its body calls.
pub(super) struct RoutingRead {
    pub(super) name: String,
    pub(super) takes_hooks: bool,
    pub(super) names_a_sleeping_wait: bool,
    pub(super) calls: BTreeSet<String>,
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether `code` names the identifier `word` as a whole word.
fn names_word(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(at, _)| {
        let before = code[..at].bytes().next_back();
        let after = code[at + word.len()..].bytes().next();
        !before.is_some_and(is_identifier_byte) && !after.is_some_and(is_identifier_byte)
    })
}

/// Every identifier in `body` that is called: followed, past whitespace and
/// any turbofish, by `(`.
fn called_names(body: &str) -> BTreeSet<String> {
    let bytes = body.as_bytes();
    let mut called = BTreeSet::new();
    let mut at = 0;
    while at < bytes.len() {
        if !is_identifier_byte(bytes[at]) || (at > 0 && is_identifier_byte(bytes[at - 1])) {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && is_identifier_byte(bytes[at]) {
            at += 1;
        }
        let mut next = at;
        if body[next..].starts_with("::<") {
            let mut depth = 0_usize;
            while next < bytes.len() {
                match bytes[next] {
                    b'<' => depth += 1,
                    b'>' => {
                        depth -= 1;
                        if depth == 0 {
                            next += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                next += 1;
            }
        }
        while next < bytes.len() && bytes[next].is_ascii_whitespace() {
            next += 1;
        }
        if bytes.get(next) == Some(&b'(') {
            called.insert(body[start..at].to_owned());
        }
    }
    called
}

/// Every `fn` item with a body in `code`, which comments, strings and
/// test-only items have already been blanked out of. A nested `fn` is read
/// on its own, and its body is also part of the body that holds it.
fn routing_reads(code: &str) -> Vec<RoutingRead> {
    let bytes = code.as_bytes();
    let mut reads = Vec::new();
    for (start, _) in code.match_indices("fn ") {
        if start > 0 && is_identifier_byte(bytes[start - 1]) {
            continue;
        }
        let after = start + "fn ".len();
        let name: String = code[after..]
            .trim_start()
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let mut depth = 0_i32;
        let mut open = None;
        for (at, byte) in bytes.iter().enumerate().skip(after) {
            match byte {
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'{' if depth == 0 => {
                    open = Some(at);
                    break;
                }
                b';' if depth == 0 => break,
                _ => {}
            }
        }
        let Some(open) = open else {
            continue;
        };
        let mut braces = 0_usize;
        let mut close = None;
        for (at, byte) in bytes.iter().enumerate().skip(open) {
            match byte {
                b'{' => braces += 1,
                b'}' => {
                    braces -= 1;
                    if braces == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.unwrap_or_else(|| panic!("the body of `fn {name}` closes"));
        let (signature, body) = (&code[start..open], &code[open..=close]);
        reads.push(RoutingRead {
            name,
            takes_hooks: signature.contains("EffectHooks"),
            names_a_sleeping_wait: names_word(body, "sleep_for") || names_word(body, "NoHooks"),
            calls: called_names(body),
        });
    }
    reads
}

/// What the hooks-routing census found: the functions that take hooks and
/// reach a wait that sleeps by default, the names that reach one, the names
/// that take hooks, and how many functions it read.
pub(super) struct RoutingCensus {
    pub(super) violations: BTreeSet<String>,
    pub(super) sleeping: BTreeSet<String>,
    pub(super) hooked: BTreeSet<String>,
    pub(super) read: usize,
}

/// The hooks-routing census over `sources`, copies of this module's files.
///
/// A wait that sleeps by default is `sleep_for`, the wait an access made with
/// no hooks sleeps by, or [`NoHooks`], whose wait is that default. A function
/// reaches one when its body names either or calls, by name, a function that
/// reaches one. A function that takes hooks and reaches one drops them: the
/// waits of that access sleep on the caller's thread whatever hooks the caller
/// passed, which on the topology coordinator is a sleep on its thread (CAS-1,
/// the record's §9.21). [`EffectHooks::registry_pause`] is not read as one: it
/// is the seam itself, the wait a routed access asks of the caller's hooks,
/// and its default is what a caller that is not the coordinator chooses.
///
/// **What it cannot see.** Calls are matched by name, so a call of another
/// type's method spelt like one that reaches a sleeping wait reads as one; and
/// a wait reached through a function value, a trait object, a closure handed
/// in from outside these files, or hooks of another type a function builds
/// for itself, is not seen at all. It reads this module's files and no other:
/// an engine call site that has hooks and calls a hook-less function is the
/// sibling sweep's (§9.21), not this census's.
pub(super) fn hooks_routing_census(sources: &[&str]) -> RoutingCensus {
    let reads: Vec<RoutingRead> = sources
        .iter()
        .flat_map(|source| {
            routing_reads(&crate::effects::production_code(
                &source.replace("\r\n", "\n"),
            ))
        })
        .filter(|read| read.name != "registry_pause")
        .collect();
    let mut sleeping: BTreeSet<String> = std::iter::once("sleep_for".to_owned())
        .chain(
            reads
                .iter()
                .filter(|read| read.names_a_sleeping_wait)
                .map(|read| read.name.clone()),
        )
        .collect();
    loop {
        let reached: Vec<String> = reads
            .iter()
            .filter(|read| !sleeping.contains(&read.name))
            .filter(|read| read.calls.iter().any(|called| sleeping.contains(called)))
            .map(|read| read.name.clone())
            .collect();
        if reached.is_empty() {
            break;
        }
        sleeping.extend(reached);
    }
    let violations = reads
        .iter()
        .filter(|read| read.takes_hooks)
        .filter(|read| {
            read.names_a_sleeping_wait || read.calls.iter().any(|called| sleeping.contains(called))
        })
        .map(|read| read.name.clone())
        .collect();
    let hooked = reads
        .iter()
        .filter(|read| read.takes_hooks)
        .map(|read| read.name.clone())
        .collect();
    RoutingCensus {
        violations,
        sleeping,
        hooked,
        read: reads.len(),
    }
}

/// The path under `src/` of this module's child `name`, built from path
/// components: `workspace_manager/<name>.rs`.
pub(super) fn child_module_path(name: &str) -> PathBuf {
    Path::new("workspace_manager")
        .join(name)
        .with_extension("rs")
}

/// This module's production files, `src/workspace_manager.rs` and every child
/// it declares outside a test-only item, as `(path under src/, text)`.
pub(super) fn this_modules_sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let parent_file = PathBuf::from("workspace_manager.rs");
    let parent = fs::read_to_string(root.join(&parent_file))
        .expect("this module's source")
        .replace("\r\n", "\n");
    let code = crate::effects::production_code(&parent);
    let children: BTreeSet<String> = code
        .match_indices("mod ")
        .filter(|(at, _)| {
            !code[..*at]
                .bytes()
                .next_back()
                .is_some_and(is_identifier_byte)
        })
        .filter_map(|(at, _)| {
            let rest = &code[at + "mod ".len()..];
            let name: String = rest
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect();
            (!name.is_empty() && rest[name.len()..].trim_start().starts_with(';')).then_some(name)
        })
        .collect();
    std::iter::once((parent_file, parent))
        .chain(children.into_iter().map(|child| {
            let file = child_module_path(&child);
            let text = fs::read_to_string(root.join(&file))
                .unwrap_or_else(|error| panic!("the declared child {}: {error}", file.display()))
                .replace("\r\n", "\n");
            (file, text)
        }))
        .collect()
}

pub(super) fn null_new_value_refuses_and_raw_git_would_not(fixture: &Fixture) {
    let existing = "refs/upstroke/runs/run-1/integration";
    let absent = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            existing,
            &fixture.head,
        )
        .expect("create");

    for null in ["0".repeat(40), "0".repeat(64)] {
        let message = refusal_of(
            &fixture
                .manager
                .compare_and_swap_ref(
                    &mut NoHooks,
                    RefSite::CompareAndSwapIntegration,
                    existing,
                    &fixture.head,
                    &null,
                )
                .expect_err("a null new value refuses the swap"),
        );
        assert!(
            message.contains("null object id") && message.contains("must not exist afterwards"),
            "the refusal must name its reason: {message}"
        );
        assert_eq!(
            fixture
                .manager
                .direct_ref_target(existing)
                .expect("read")
                .as_deref(),
            Some(fixture.head.as_str()),
            "and the ref is still there"
        );

        let message = refusal_of(
            &fixture
                .manager
                .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, absent, &null)
                .expect_err("a null new value refuses the create"),
        );
        assert!(
            message.contains("null object id"),
            "the refusal must name its reason: {message}"
        );
        assert_eq!(
            fixture.manager.direct_ref_target(absent).expect("read"),
            None,
            "and nothing was created"
        );
    }

    // The measurement the refusals are derived from, in this repository's
    // own format: raw Git deletes through the swap when the old value
    // matches, and creates nothing through the create when the ref is
    // absent, exiting 0 both times.
    let null = "0".repeat(fixture.head.len());
    let raw = git_out(
        &fixture.base,
        &["update-ref", "--no-deref", existing, &null, &fixture.head],
    );
    assert!(
        raw.status.success()
            && fixture
                .manager
                .direct_ref_target(existing)
                .expect("read")
                .is_none(),
        "raw `git update-ref <ref> <null> <old>` deletes when the old value matches; that is why \
         the primitive refuses it"
    );
    let raw = git_out(
        &fixture.base,
        &["update-ref", "--no-deref", absent, &null, ""],
    );
    assert!(
        raw.status.success()
            && fixture
                .manager
                .direct_ref_target(absent)
                .expect("read")
                .is_none(),
        "raw `git update-ref <ref> <null> \"\"` exits 0 and creates nothing; that is why the \
         primitive refuses it"
    );
}

/// Git's enumeration dies on the registration at `admin`, whose `commondir`
/// holds no bytes.
///
/// Read by that signature — a read of no bytes, and a message naming the file
/// — and never by the word the platform renders for the errno nothing set:
/// glibc prints `Success` and macOS `Undefined error: 0` for this same failure
/// (`PR5-RD-002`), so a check on either word misses the other platform.
pub(super) fn assert_enumeration_dies_on(fixture: &Fixture, admin: &Path) {
    assert_eq!(
        fs::metadata(admin.join("commondir"))
            .expect("the torn commondir")
            .len(),
        0,
        "the read Git fails is a read of no bytes"
    );
    let message = refusal_of(
        &fixture
            .manager
            .worktree_records()
            .expect_err("Git's enumeration dies on a zero-length commondir"),
    );
    let name = admin
        .file_name()
        .expect("an administrative directory has a name")
        .to_string_lossy()
        .into_owned();
    assert!(
        message.contains(&name) && message.contains("commondir"),
        "the enumeration dies on {name}'s commondir: {message}"
    );
}

/// **The fail-closed half, pinned so that no later simplification turns the
/// repair fail-open:** a torn registration that no intent of this execution
/// root names is never removed, skipped, scanned around or read as absent, and
/// the reclaim refuses on Git's enumeration of it — the same refusal whichever
/// order the reclaim removes worktrees and intents in.
///
/// Two shapes, each torn the way a killed `git worktree add` tears it: the
/// user's own linked worktree outside the execution root, and a checkout in
/// one of this root's slot namespaces that no intent names. The forced
/// removal repairs only an administrative directory it has bound to the slot
/// being removed, and an intent's removal only one bound to a slot another
/// intent names (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`), so neither is the
/// reclaim's: both are left byte for byte, with their checkouts, and the
/// reclaim's one intent outlives the refusal. The path reaches Git as the
/// bytes it is, so a scratch root whose name no UTF-8 spells tears the
/// registration of the checkout the test names and not of another.
#[test]
fn a_torn_registration_no_intent_names_still_refuses_the_reclaim() {
    for shape in ["foreign", "unintended"] {
        let fixture = Fixture::created(&format!("torn-unproved-{shape}"));
        let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let torn = if shape == "foreign" {
            fixture.root.join("user-worktree")
        } else {
            fixture.manager.slot_path(&fixture.task("charlie", 1))
        };
        git_os(
            &fixture.base,
            &[
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("-q"),
                OsStr::new("--detach"),
                torn.as_os_str(),
                OsStr::new(&fixture.head),
            ],
        );
        let admin = tear_registration(&fixture.manager, &torn);
        assert_enumeration_dies_on(&fixture, &admin);
        let admin_before = tree_bytes(&admin);
        let checkout_before = tree_bytes(&torn);

        let message = refusal_of(
            &fixture
                .manager
                .reclaim_intents(&mut NoHooks)
                .expect_err("a torn registration no intent names refuses the reclaim"),
        );
        assert!(
            message.contains("commondir"),
            "{shape}: the refusal is Git's enumeration dying on the torn registration: {message}"
        );
        assert_eq!(
            tree_bytes(&admin),
            admin_before,
            "{shape}: the torn registration is untouched"
        );
        assert_eq!(
            tree_bytes(&torn),
            checkout_before,
            "{shape}: and so is its checkout"
        );
        assert!(
            fixture.manager.intent_path(&alpha).exists(),
            "{shape}: the refusal comes before the reclaim removes its intent"
        );
        assert_enumeration_dies_on(&fixture, &admin);
    }
}

/// `target` relative to `from`, both canonicalised: `..` up to the common
/// ancestor, then down. What Git 2.48's `worktree.useRelativePaths` writes.
pub(super) fn relative_from(from: &Path, target: &Path) -> PathBuf {
    let from = fs::canonicalize(from).expect("from exists");
    let target = fs::canonicalize(target).expect("target exists");
    let mut from = from.components().peekable();
    let mut target = target.components().peekable();
    while from.peek().is_some() && from.peek() == target.peek() {
        from.next();
        target.next();
    }
    let mut relative = PathBuf::new();
    for _ in from {
        relative.push("..");
    }
    for component in target {
        relative.push(component);
    }
    relative
}

/// One entry of a [`tree_bytes`] snapshot: what the name is, and its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TreeEntry {
    /// A directory, recorded so a deleted empty one is a difference.
    Dir,
    /// A regular file and its bytes.
    File(Vec<u8>),
    /// A symbolic link or junction and its target, never followed.
    Link(PathBuf),
}

/// Everything under `root`, by path relative to it: every directory, every
/// regular file with its bytes, every symbolic link or junction with its target. Nothing
/// is followed, so replacing a file with a link to equal bytes is a
/// difference, and so is a deleted empty directory.
pub(super) fn tree_bytes(root: &Path) -> std::collections::BTreeMap<PathBuf, TreeEntry> {
    fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, TreeEntry>) {
        for entry in fs::read_dir(dir).expect("list a directory the test created") {
            let path = entry.expect("a directory entry").path();
            let relative = path
                .strip_prefix(root)
                .expect("an entry is under its root")
                .to_path_buf();
            let metadata = fs::symlink_metadata(&path).expect("entry metadata");
            if is_reparse_point(&metadata) {
                out.insert(
                    relative,
                    TreeEntry::Link(fs::read_link(&path).expect("read a link's target")),
                );
            } else if metadata.is_dir() {
                out.insert(relative, TreeEntry::Dir);
                walk(root, &path, out);
            } else {
                out.insert(
                    relative,
                    TreeEntry::File(fs::read(&path).expect("read an entry")),
                );
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    // Only an actual not-found is an absent tree, which the empty map records
    // as a difference from a present one; any other failure is the test's.
    match fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() && !is_reparse_point(&metadata) => {
            out.insert(PathBuf::new(), TreeEntry::Dir);
            walk(root, root, &mut out);
        }
        Ok(_) => panic!("{} is not a directory", root.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", root.display()),
    }
    out
}

/// PR11's registry lock (the working record's R-X). Threads add and remove
/// snapshots through their own clones of one manager, as the coordinator's
/// pipelines do beside its task and staging worktrees: every removal prunes the
/// repository's registry and every funnel enumerates it, and Git 2.43's registry
/// is not safe against itself (`git worktree add` raced by `prune` or `list`
/// fails, measured in the record's §8), so the lock is what keeps every cycle
/// here from failing.
///
/// **Since #329 its accesses wait to the production deadline** (#329's record,
/// §9.31, B14). Under the tolerant registry access they race each other's
/// registry writes and are attempted again, and one attempt the platform
/// makes slow must not spend the test build's 500 ms first.
#[test]
fn concurrent_snapshot_adds_and_removals_on_one_repository_never_fail() {
    const THREADS: u32 = 4;
    const ROUNDS: u32 = 30;

    let fixture = Fixture::created("registry-lock");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let failures: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let manager = fixture.manager.clone();
                let head = fixture.head.clone();
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    for round in 1..=ROUNDS {
                        let name = SnapshotName::gates(thread, 0, round);
                        match manager.add_snapshot(
                            &mut NoHooks,
                            &name,
                            &SnapshotInput::Commit(oid(&head)),
                        ) {
                            Ok(snapshot) => {
                                if let Err(error) = manager.remove_snapshot(&mut NoHooks, &snapshot)
                                {
                                    failures.push(format!("removing {name}: {error}"));
                                }
                            }
                            Err(error) => failures.push(format!("adding {name}: {error}")),
                        }
                    }
                    failures
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker thread"))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} of {} add/remove cycles failed: {failures:#?}",
        failures.len(),
        THREADS * ROUNDS
    );
    assert!(
        fixture.manager.intents().expect("intents").is_empty(),
        "every snapshot went with its intent"
    );
    assert_eq!(
        fixture
            .manager
            .worktree_records()
            .expect("the registry enumerates")
            .len(),
        1,
        "only the base checkout is still registered"
    );
}

/// A snapshot of task `key` beside the one a witness adds, through the
/// production funnels: its checkout path.
#[cfg(unix)]
pub(super) fn a_sibling_snapshot(fixture: &Fixture, key: u32) -> PathBuf {
    fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(key, 0, 1),
            &SnapshotInput::Commit(oid(&fixture.head)),
        )
        .expect("the sibling snapshot")
        .path()
        .to_path_buf()
}

/// Review round 4's `R4-REG-1` (the PR11 record, §13): `LinkedChild::spawn`
/// started the reader of the child's stdout before anything owned the child, so
/// a reader thread the system could not create unwound past a bare
/// `std::process::Child`, whose drop neither kills nor reaps, and the child
/// outlived its failed constructor. The reader is refused for real here -- its
/// builder asks for a stack no address space can map, so the thread's creation
/// fails in the OS (`pthread_create` answers `EAGAIN`) -- and the constructor must
/// unwind through the owner's drop, leaving nothing under the child's pid, not
/// even a zombie. The child is given a name no test has, so it runs nothing and
/// leaves nothing of its own. Unix, because what answers for a pid is
/// `fixture::process_exists`; the construction is the same code on Windows.
#[cfg(unix)]
#[test]
fn a_linked_child_whose_reader_cannot_be_started_is_killed_and_reaped() {
    const NO_SUCH_TEST: &str = "workspace_manager::tests::no_test_is_named_this";
    let scratch = scratch("linked-reader-refused");
    let stderr = scratch.path().join("stderr.log");
    let asked = std::cell::Cell::new(None);
    let refusal = panic_message(|| {
        drop(super::fixture::LinkedChild::spawn_with(
            NO_SUCH_TEST,
            &[],
            &stderr,
            |pid| {
                asked.set(Some(pid));
                crate::agent::proc::test_support::readiness::unstartable_reader()
            },
        ));
    });
    let pid = asked
        .get()
        .expect("the constructor spawned its child and asked for the child's reader");
    let refusal = refusal.unwrap_or_else(|| {
        panic!("the linked child {pid} was constructed although its reader could not be started")
    });
    let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .and_then(|(_, rest)| rest.split(' ').next().map(str::to_owned))
        })
        .map_or_else(String::new, |state| format!(" (its state: {state})"));
    assert!(
        !super::fixture::process_exists(pid),
        "the linked child {pid} outlived its failed constructor, neither killed nor reaped{state}; \
         the constructor failed with: {refusal}"
    );
}

/// Every loose object in `objects/??/`, sorted.
///
/// Loose rather than `fsck`-reachable on purpose: a tree `write-tree`
/// creates is referenced by nothing, so a reachability oracle would not see
/// it, and the thing `identity` forbids is the *write*, not the reference.
pub(super) fn loose_objects(common_git_dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let objects = common_git_dir.join("objects");
    let Ok(fanout) = fs::read_dir(&objects) else {
        return found;
    };
    for entry in fanout.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() != 2 || !name.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        if let Ok(inner) = fs::read_dir(entry.path()) {
            for object in inner.flatten() {
                found.push(format!("{name}{}", object.file_name().to_string_lossy()));
            }
        }
    }
    found.sort();
    found
}

/// One `-z --name-status` record: a status field and its path fields.
pub(super) fn status_record(status: &[u8], paths: &[&[u8]]) -> Vec<u8> {
    let mut bytes = status.to_vec();
    bytes.push(0);
    for path in paths {
        bytes.extend_from_slice(path);
        bytes.push(0);
    }
    bytes
}

// Hostile, and hostile in independent directions: order, case,
// separators inside a name, a multi-byte name, a name that is longer
// than any plausible buffer, and a leading-dot name. The status letters
// vary independently of the paths, so a decoder that ignored the status
// field and one that mis-read it are different observations.
pub(super) const HOSTILE_STATUS_PATHS: &[(&[u8], &[u8])] = &[
    (b"M", b"src/Zebra/UBER.rs"),
    (b"A", b"a b/c\td.rs"),
    (b"D", b".hidden"),
    (b"T", "docs/\u{fc}nicode.md".as_bytes()),
    (
        b"M",
        b"a/very/deep/directory/chain/that/keeps/going/well/past/any/plausible/buffer/size/f.rs",
    ),
    (b"A", b"build.rs"),
];

pub(super) fn rename_and_copy_records() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&status_record(
        b"R100",
        &[b"src/auth.rs", b"archive/auth.rs"],
    ));
    bytes.extend_from_slice(&status_record(b"C75", &[b"src/lib.rs", b"src/copy.rs"]));
    bytes.extend_from_slice(&status_record(b"A", &[b"src/added.rs"]));
    bytes.extend_from_slice(&status_record(b"D", &[b"src/gone.rs"]));
    bytes
}

pub(super) fn unparsable_status_records() -> [(&'static str, Vec<u8>); 7] {
    [
        ("--name-only output, where a path arrives as a status", {
            let mut bytes = Vec::new();
            for path in [b"archive/auth.rs".as_slice(), b"src/added.rs".as_slice()] {
                bytes.extend_from_slice(path);
                bytes.push(0);
            }
            bytes
        }),
        (
            "a rename record with only one endpoint",
            status_record(b"R100", &[b"src/auth.rs"]),
        ),
        (
            "a status letter that is not one of Git's",
            status_record(b"Z", &[b"src/auth.rs"]),
        ),
        (
            "a single-endpoint letter carrying a score",
            status_record(b"M50", &[b"src/auth.rs"]),
        ),
        (
            "a rename letter carrying no score",
            status_record(b"R", &[b"src/auth.rs", b"archive/auth.rs"]),
        ),
        (
            "a rename score that is not a number",
            status_record(b"Rxx", &[b"src/auth.rs", b"archive/auth.rs"]),
        ),
        (
            "a status field that does not decode",
            status_record(b"\xff", &[b"src/auth.rs"]),
        ),
    ]
}

/// A well-formed SHA-1 object id of an object no fixture has: it passes every
/// argument check and then makes the Git child itself fail, which is the only
/// way into a funnel body's failure path.
pub(super) const ABSENT_COMMIT: &str = "0000000000000000000000000000000000000001";

/// The index a worktree-inspecting **read** leaves behind, so a test can say
/// what a classification wrote.
pub(super) fn worktree_index(path: &Path) -> Vec<u8> {
    let index = git_dir_of(path)
        .expect("inspect the git directory")
        .expect("a linked worktree has one")
        .join("index");
    fs::read(&index).expect("the index file")
}

/// How a name is planted for the temporary-object classification table in
/// `super`.
#[derive(Clone, Copy)]
pub(super) enum Planted {
    File,
    Directory,
}

/// The paths this git's own `prune -n` names as stale temporaries — "Removing
/// stale temporary file …" and "… directory …" — with `\` read as `/` so a
/// Windows spelling of the store compares the same.
pub(super) fn prune_names(repository: &Path) -> Vec<String> {
    let output = git_out(repository, &["prune", "-n"]);
    assert!(
        output.status.success(),
        "git prune -n: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            line.strip_prefix("Removing stale temporary file ")
                .or_else(|| line.strip_prefix("Removing stale temporary directory "))
        })
        .map(|path| path.replace('\\', "/"))
        .collect()
}

/// Reserve an absent pair, independently of the fixture's timestamp-dependent
/// object names. Checking both spellings also works on case-sensitive stores.
pub(super) fn unused_alphabetic_fan_out_pair(objects: &Path) -> (PathBuf, PathBuf) {
    for prefix in 0_u8..=255 {
        let name = format!("{prefix:02x}");
        let upper_name = name.to_ascii_uppercase();
        if name == upper_name {
            continue;
        }
        let lower = objects.join(name);
        let upper = objects.join(upper_name);
        let absent = [&lower, &upper]
            .into_iter()
            .all(|path| match fs::symlink_metadata(path) {
                Ok(_) => false,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                Err(error) => panic!("inspect unused fan-out {}: {error}", path.display()),
            });
        if absent {
            return (lower, upper);
        }
    }
    panic!("the small fixture must leave an unused alphabetic fan-out pair");
}

/// The declaration under which
/// `the_temporary_object_scan_resolves_case_aliases_as_the_filesystem_does`
/// *requires* its native casefold branch rather than observing it. Set to
/// `1`, it says that the temporary directory this suite runs under folds
/// case: of the steps that run the full suite, `ci.yml` sets it on the
/// `macos-latest` test shard step and on the suite step of `test-windows-hosted`,
/// which runs the Windows suite on `windows-latest`; the capture steps in
/// `build-tests-macos` and `build-tests-windows` (ahead of the shards) carry
/// the same map. Unset, empty, or anything but `1`, the test
/// asserts the scan against whatever the filesystem does.
pub(super) const TEMP_FOLDS_CASE: &str = "UPSTROKE_TEST_TEMP_FOLDS_CASE";
