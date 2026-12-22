#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A base that does not carry [`NO_REPLACEMENT_OBJECTS`] **and carries no other
/// ambient control over `refs/replace/*` either**, so a role process composed
/// from it cannot pass by inheriting one.
///
/// `HostEnvironment::from_process` is the production base and `HostRunner::run`
/// clears the ambient environment before installing what `compose` returned; a
/// suite that took the process environment unfiltered would be asserting about
/// whatever the machine running it happened to export.
///
/// **Removing one name was not enough, and that is round 3's blocking finding**
/// (PR #271). Until now this filtered `GIT_NO_REPLACE_OBJECTS` out of
/// `std::env::vars_os()` and passed everything else through, so mutating
/// `HostRunner::run` to discard the pair from the composed environment exited
/// `101` normally and **`0`** under `GIT_CONFIG_COUNT=1
/// GIT_CONFIG_KEY_0=core.useReplaceRefs GIT_CONFIG_VALUE_0=false` -- measured,
/// all seven non-ignored `replacement` tests green against unrepaired code. The
/// base is now [`environment_without_ambient_replacement_controls`] with that
/// one pair taken out of it, which is the enumeration; the measurement that
/// does not depend on the enumeration is
/// [`assert_a_role_process_sees_replacements`].
fn base_without_replacement_isolation() -> HostEnvironment {
    let case = KeyCase::current();
    let base: Vec<(OsString, OsString)> = environment_without_ambient_replacement_controls()
        .into_iter()
        .filter(|(key, _)| !case.same_key(key, std::ffi::OsStr::new(NO_REPLACEMENT_OBJECTS.0)))
        .collect();
    HostEnvironment::with_base(base, case)
}

/// Refuse to measure the role-process path through a runner whose own role
/// processes cannot see a replacement in the first place.
///
/// [`assert_replacement_controls_pinned`] answers for *this* process, and this
/// process is not where the claim lives: `HostRunner::run` calls `env_clear`
/// and installs what `compose` returned, so the only environment a role process
/// has is the composed one, less the work-tree context the runner sheds in a
/// work tree the engine made, the four selectors, and with a relative
/// `GIT_COMMON_DIR` given as the absolute path it names at the started
/// checkout. This probe is that exact runner --
/// [`base_without_replacement_isolation`], read as [`ObjectGraph::AsReplaced`],
/// which is the one setting that makes `compose` leave the pair off -- run over
/// a throwaway repository carrying a replacement. It must read the
/// **replacing** object. If it reads the recorded one, replacements are dead in
/// the composed environment and the role-process replacement witness in `super`
/// would read the judged tree whatever production did.
///
/// This is the half that depends on no list of names: an eighteenth mechanism
/// costs this panic rather than a silent pass.
pub(super) fn assert_a_role_process_sees_replacements(tag: &str) {
    let tree = scratch(&format!("role-replacement-live-{tag}"));
    let root = tree.path();
    let repo = root.join("repo");
    create_dir(&repo);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "tests@upstroke.local"]);
    git(&repo, &["config", "user.name", "upstroke tests"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    git(&repo, &["config", "core.eol", "lf"]);

    write_file(&repo.join("probe.txt"), b"recorded\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "recorded"]);
    let recorded = git(&repo, &["rev-parse", "HEAD"]);

    write_file(&repo.join("probe.txt"), b"replacing\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "replacing"]);
    git(&repo, &["replace", &recorded, "HEAD"]);
    assert_eq!(
        git(
            &repo,
            &["for-each-ref", "--format=%(refname)", "refs/replace/"]
        ),
        format!("refs/replace/{recorded}"),
        "`{tag}`: `git replace` did not write under `refs/replace/`, so this \
         probe would answer a question it was not asked"
    );

    let runner = HostRunner::new()
        .with_environment(base_without_replacement_isolation().reading(ObjectGraph::AsReplaced));
    let shown = gate_in(&runner, &repo, &["show", &format!("{recorded}:probe.txt")]);
    assert_eq!(
        shown.stdout,
        "replacing\n",
        "`{tag}`: a role process composed from this base does not honour \
         `refs/replace/*` at all, so the role-process replacement witness in \
         `super` would read the judged tree whatever production installed. The \
         enumerated controls this process carries are {:?}; if none of them \
         explains this, the enumeration is missing a mechanism and closing it \
         is the fix",
        ambient_replacement_controls()
    );
}

/// One `git` gate, run through the production runner in `workspace`.
fn gate_in(runner: &HostRunner, workspace: &Path, args: &[&str]) -> ProcessOutput {
    let request = crate::runner::gate_request(
        CommandSpec {
            program: "git".to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace.to_path_buf(),
        std::time::Duration::from_secs(120),
        InvocationId::attempt(
            TaskKey(0),
            GenerationId(0),
            AttemptNumber(1),
            AttemptRole::Gate(0),
            0,
        ),
    );
    let output = runner.run_blocking(&request).expect("the gate ran");
    assert_eq!(
        output.code,
        Some(0),
        "git {args:?} in {}: {output:?}",
        workspace.display()
    );
    output
}

pub(super) fn assert_snapshot_uses_judged_tree(
    fixture: &Fixture,
    judged_tree: &str,
    other_commit: &str,
) {
    let snapshot = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 1, 1),
            &SnapshotInput::Tree {
                tree: oid(judged_tree),
                parent: oid(other_commit),
            },
        )
        .expect("the judged tree is a tree of this repository");

    // The fixture pins `core.autocrlf=false` and `core.eol=lf`, so the bytes
    // checked out are the bytes committed on every platform and this
    // comparison is about which blob, not about line endings.
    assert_eq!(
        fs::read_to_string(snapshot.path().join("replaced.txt")).expect("the checkout"),
        "A\n",
        "the snapshot materialises the judged tree, not the object replacing it"
    );
    let recorded = git(
        &fixture.base,
        &["cat-file", "commit", snapshot.head().as_str()],
    );
    assert!(
        recorded.contains(&format!("tree {judged_tree}")),
        "the ephemeral commit records the judged tree: {recorded}"
    );

    fixture
        .manager
        .remove_snapshot(&mut NoHooks, &snapshot)
        .expect("Snapshot.Remove + Snapshot.RemoveIntent");
}

pub(super) fn assert_role_reads_judged_tree(
    fixture: &Fixture,
    judged_tree: &str,
    other_commit: &str,
) {
    let snapshot = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 1, 1),
            &SnapshotInput::Tree {
                tree: oid(judged_tree),
                parent: oid(other_commit),
            },
        )
        .expect("the judged tree is a tree of this repository");

    // The fixture pins `core.autocrlf=false` and `core.eol=lf`, so what a role
    // process reads back is the blob and not the platform's line endings.
    assert_eq!(
        fs::read_to_string(snapshot.path().join("replaced.txt")).expect("the checkout"),
        "A\n",
        "the manager's own commands already materialise the judged tree"
    );

    let runner = HostRunner::new().with_environment(base_without_replacement_isolation());
    let shown = gate_in(&runner, snapshot.path(), &["show", "HEAD:replaced.txt"]);
    assert_eq!(
        shown.stdout, "A\n",
        "a gate reading the snapshot through Git read the object `git replace` \
         points at, not the tree the snapshot was taken of"
    );
    let status = gate_in(&runner, snapshot.path(), &["status", "--porcelain"]);
    assert_eq!(
        status.stdout.trim(),
        "",
        "a gate saw the untouched snapshot as dirty, because Git compared its \
         index against the replacing tree"
    );

    fixture
        .manager
        .remove_snapshot(&mut NoHooks, &snapshot)
        .expect("Snapshot.Remove + Snapshot.RemoveIntent");
}

pub(super) fn assert_quiescence_over_replaced_tree(fixture: &Fixture) {
    let slot = fixture.add_task(&mut NoHooks, "q", 1);
    let path = fixture
        .manager
        .slot_target(&slot)
        .expect("the worktree path");

    let held = git(&path, &["rev-parse", "HEAD^{tree}"]);
    let other = git(
        &fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", fixture.seed)],
    );
    assert_ne!(held, other, "two distinct trees");

    assert!(
        matches!(
            fixture
                .manager
                .verify_worktree(&mut NoHooks, &slot, &Quiescence::HoldsTree(held.clone()))
                .expect("verify"),
            Ok(())
        ),
        "the worktree holds its own tree before anything is installed"
    );

    git(&fixture.base, &["replace", &held, &other]);
    assert_eq!(
        git(&fixture.base, &["replace", "-l"]),
        held,
        "the replacement is in place"
    );

    let verdict = fixture
        .manager
        .verify_worktree(&mut NoHooks, &slot, &Quiescence::HoldsTree(held.clone()))
        .expect("verify");
    assert!(
        matches!(verdict, Ok(())),
        "a worktree nothing wrote to is quiescent; Git answered about \
         `refs/replace/{held}` instead: {verdict:?}"
    );
}

/// Where [`the_neutraliser_defeats_every_ambient_control_it_enumerates`] tells
/// its probe to do the work, and which of the two questions to answer;
/// `#[ignore]`-guarded for the reason [`REPLACEMENT_WITNESS`] is.
///
/// `pinned` is the neutralised leg: the names and then the measurement. `live`
/// is the controlled leg, and it asks **only** the measurement -- a controlled
/// leg that also checked the pinned names would fail for want of the pins
/// whatever the hostile value did, which would make it no evidence that the row
/// is a control at all, and so no evidence that the neutralised leg above it
/// means anything.
pub(super) const REPLACEMENT_CONTROL_PROBE: &str = "UPSTROKE_PR271_REPLACEMENT_CONTROL_PROBE";

/// Whether a row of [`hostile_replacement_environments`] has to be a control on
/// every Git this suite runs on, or only on the ones that have it.
///
/// [`Reach::SomeGits`] is not a loophole: the row's neutralised leg is asserted
/// either way, and a row that is inert on this Git cannot be a masking vector
/// on this Git. What it admits is that Git changed. The one row that needs it
/// is the uncounted indexed configuration pair, and the reason is now measured
/// rather than assumed -- see that row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Reach {
    EveryGit,
    SomeGits,
}

/// Which of a row's three legs to run.
///
/// The two that matter are [`Leg::Controlled`] and [`Leg::Treated`], and they
/// differ **only** by the row's treatment: both start from the neutralised
/// environment, both lift exactly the pins that would mask the row, and the
/// first must be replacement-live. That is what makes the second's failure
/// attributable to the row (PR #271, round 4). Until now the treated leg took
/// this process's environment raw, so `GIT_CONFIG_NOSYSTEM=1` exported into the
/// suite made the `GIT_CONFIG_SYSTEM` row inert and the grid exited `101`
/// blaming the row; and in the masking direction, an inert treatment
/// substituted for a real one exited `101` cleanly but **`0`** under an
/// exported `GIT_NO_REPLACE_OBJECTS=1`, because the grid credited the
/// environment's own suppression to the row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Leg {
    /// Neutralised, the row's masking pins lifted, the row's controlled values
    /// applied, and **no treatment**. Must be replacement-live.
    Controlled,
    /// [`Leg::Controlled`] plus the row's treatment. This is where the row is
    /// measured to be a control at all.
    Treated,
    /// The row's controlled values and treatment applied as an operator's
    /// environment would have them, and *then* the neutralisation. Must be
    /// replacement-live: this is the claim the whole grid exists for.
    Neutralised,
}

/// One hostile environment per mechanism the enumeration claims to close,
/// built over `root`.
///
/// Every row is a way an operator, a wrapper or a machine can decide Git's
/// replacement behaviour for a child, measured one at a time on git 2.43.0.
/// The last row sets all of them at once, because a neutraliser that closes
/// each in isolation and leaves one open in combination is the shape this
/// pull request has already shipped twice.
pub(super) struct HostileEnvironment {
    pub(super) name: &'static str,
    pub(super) reach: Reach,
    /// Pins [`without_ambient_replacement_controls`] installs that would mask
    /// this row, lifted from the controlled and treated legs alike so the row
    /// can act at all -- and never from the neutralised leg, which is the one
    /// asserting those pins win.
    ///
    /// Measured, git 2.43.0: `GIT_CONFIG_SYSTEM` is ignored outright while
    /// `GIT_CONFIG_NOSYSTEM` is set, and `HOME`/`XDG_CONFIG_HOME` are not read
    /// at all while `GIT_CONFIG_GLOBAL` is. A row whose pin is not lifted is
    /// not a weaker row, it is no row.
    pub(super) lifted: &'static [&'static str],
    /// What puts the *dimension* this row acts in into a known,
    /// replacement-live state once its pins are lifted. Applied to the
    /// controlled leg and to the treated leg.
    pub(super) controlled: Vec<(String, OsString)>,
    /// What makes the row hostile: the only difference between the controlled
    /// leg and the treated one.
    pub(super) treatment: Vec<(String, OsString)>,
}

fn hostile_replacement_environments(root: &Path) -> Vec<HostileEnvironment> {
    let disables = root.join("disables.cfg");
    write_file(&disables, b"[core]\n\tuseReplaceRefs = false\n");
    // Written by Git's own configuration writer rather than by `format!`
    // (PR #271, round 4). A path is not a config value: measured on git
    // 2.43.0, an unquoted `.display()` of a directory containing `#` is
    // truncated at the comment character and the row silently stops being a
    // control, and one containing a backslash is read as an escape -- `git
    // config --list` over it exits `128`, `bad config line 2`. `git config
    // --file` quotes the first and doubles the second, and both then resolve.
    let including = root.join("including.cfg");
    write_include_path(&including, &disables);
    let home = root.join("home");
    write_file(
        &home.join(".gitconfig"),
        b"[core]\n\tuseReplaceRefs = false\n",
    );
    let xdg = root.join("xdg");
    write_file(
        &xdg.join("git").join("config"),
        b"[core]\n\tuseReplaceRefs = false\n",
    );
    let empty_home = root.join("empty-home");
    create_dir(&empty_home);
    let empty_xdg = root.join("empty-xdg");
    create_dir(&empty_xdg);
    // A template directory is the seventeenth mechanism, and it acts at
    // repository *creation*: `git init` copies this `config` into the new
    // repository's own, above everything `git init` writes there (measured,
    // git 2.43.0). Nothing an environment does afterwards can undo it, which
    // is why the probe's own `git init` runs in the environment under test.
    let template = root.join("template");
    write_file(
        &template.join("config"),
        b"[core]\n\tuseReplaceRefs = false\n",
    );

    let set = |key: &str, value: &OsStr| (key.to_owned(), value.to_owned());
    let row = |name: &'static str,
               reach: Reach,
               lifted: &'static [&'static str],
               controlled: Vec<(String, OsString)>,
               treatment: Vec<(String, OsString)>| HostileEnvironment {
        name,
        reach,
        lifted,
        controlled,
        treatment,
    };
    // Both file-backed rows below read a `HOME`/`XDG_CONFIG_HOME` pair, and
    // both legs of each get the same pair: only the one variable under test
    // differs between them.
    let neutral_dirs = || {
        vec![
            set("HOME", empty_home.as_os_str()),
            set("XDG_CONFIG_HOME", empty_xdg.as_os_str()),
        ]
    };
    let rows: Vec<HostileEnvironment> = vec![
        row(
            "GIT_NO_REPLACE_OBJECTS",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_NO_REPLACE_OBJECTS", OsStr::new("1"))],
        ),
        row(
            "an indexed config pair, counted",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![
                set("GIT_CONFIG_COUNT", OsStr::new("1")),
                set("GIT_CONFIG_KEY_0", OsStr::new("core.useReplaceRefs")),
                set("GIT_CONFIG_VALUE_0", OsStr::new("false")),
            ],
        ),
        // `Reach::SomeGits`, and the measurement behind it is corrected here
        // (PR #271, round 4). The claim this row used to carry -- that a lone
        // `GIT_CONFIG_KEY_0` takes effect on git 2.43.0 with no count -- was an
        // artefact of the environment it was measured in: this box's build
        // wrapper exports `GIT_CONFIG_COUNT=1` with an indexed pair of its own
        // into every `cargo test`, so the "uncounted" pair was counted. With
        // the count genuinely lifted, `git config --get core.useReplaceRefs`
        // exits `1` and prints nothing on git 2.43.0, and exits `0` printing
        // `false` with the count at `1`. The row is inert on this Git, kept as
        // `SomeGits` because the pair is real wherever a count reaches it and
        // the neutralised leg is asserted either way.
        row(
            "an indexed config pair, uncounted",
            Reach::SomeGits,
            &["GIT_CONFIG_COUNT"],
            Vec::new(),
            vec![
                set("GIT_CONFIG_KEY_0", OsStr::new("core.useReplaceRefs")),
                set("GIT_CONFIG_VALUE_0", OsStr::new("false")),
            ],
        ),
        row(
            "GIT_CONFIG_PARAMETERS",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set(
                "GIT_CONFIG_PARAMETERS",
                OsStr::new("'core.usereplacerefs'='false'"),
            )],
        ),
        row(
            "GIT_CONFIG_GLOBAL",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_CONFIG_GLOBAL", disables.as_os_str())],
        ),
        row(
            "GIT_CONFIG_SYSTEM",
            Reach::EveryGit,
            &["GIT_CONFIG_NOSYSTEM"],
            Vec::new(),
            vec![set("GIT_CONFIG_SYSTEM", disables.as_os_str())],
        ),
        row(
            "GIT_CONFIG_GLOBAL through include.path",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_CONFIG_GLOBAL", including.as_os_str())],
        ),
        row(
            "HOME",
            Reach::EveryGit,
            &["GIT_CONFIG_GLOBAL"],
            neutral_dirs(),
            vec![set("HOME", home.as_os_str())],
        ),
        row(
            "XDG_CONFIG_HOME",
            Reach::EveryGit,
            &["GIT_CONFIG_GLOBAL"],
            neutral_dirs(),
            vec![set("XDG_CONFIG_HOME", xdg.as_os_str())],
        ),
        row(
            "GIT_REPLACE_REF_BASE",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_REPLACE_REF_BASE", OsStr::new("refs/elsewhere/"))],
        ),
        row(
            "GIT_TEMPLATE_DIR",
            Reach::EveryGit,
            &[],
            Vec::new(),
            vec![set("GIT_TEMPLATE_DIR", template.as_os_str())],
        ),
    ];
    let mut everything: Vec<(String, OsString)> = rows
        .iter()
        .flat_map(|row| row.treatment.iter().cloned())
        .collect();
    // `GIT_CONFIG` is enumerated and neutralised but is not a row of its own,
    // because it is not a control over what a Git child *reads*: measured, a
    // probe under it still honours `refs/replace/*`, and git-config(1) says the
    // variable has no effect on commands other than `git config`. What it
    // captures is a fixture's own `git config` **write**, which
    // `a_redirected_git_config_cannot_capture_a_fixtures_own_pin` measures
    // directly. It rides in the combination so the neutralised leg still has to
    // survive it beside everything else.
    everything.push(set("GIT_CONFIG", disables.as_os_str()));
    let mut rows = rows;
    rows.push(row(
        "all of them at once",
        Reach::EveryGit,
        // Every pin any row lifts, because the combination is every row.
        &[
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_GLOBAL",
        ],
        neutral_dirs(),
        everything,
    ));
    rows
}

/// A probe leg's exit status, said in a sentence a CI log's reader can use.
fn probe_outcome(status: std::process::ExitStatus) -> String {
    match status.code() {
        Some(0) => "replacements live".to_owned(),
        Some(code) if code == REPLACEMENT_DISABLED_EXIT => {
            "a Git child did not honour `refs/replace/*`".to_owned()
        }
        Some(code) => format!("the probe itself failed, exit {code}"),
        None => format!("the probe was killed by a signal ({status:?})"),
    }
}

/// Every name in the enumeration earns its place, and the measurement catches
/// what no name list reaches (PR #271, rounds 3 and 4).
///
/// The neutralisation is only *exercised* when the control it removes is
/// actually set, and CI sets none of them -- so without this grid a name could
/// be dropped from [`without_ambient_replacement_controls`] and nothing would
/// go red until a reviewer exported it, which is exactly how rounds 1 and 2
/// were found.
///
/// **Each row is run three times, and the first run is why the other two mean
/// anything** (round 4). [`Leg::Controlled`] establishes that the row's own
/// dimension is replacement-live before the treatment goes in;
/// [`Leg::Treated`] adds the treatment and nothing else, so a failure there is
/// the row's; [`Leg::Neutralised`] sets the hostile values as an operator would
/// and requires the neutralisation to win. A treated leg that ends in anything
/// but `0` or [`REPLACEMENT_DISABLED_EXIT`] is a **setup failure** and is
/// reported as one rather than counted as suppression -- a malformed
/// configuration file makes `git` exit `128`, and a grid that reads that as
/// evidence is a grid that passes for the wrong reason.
///
/// Every row is reported rather than the first failing one, because a grid that
/// stops at row 3 tells a CI run's reader nothing about rows 4 to 12.
///
/// `HOME`, `XDG_CONFIG_HOME` and `GIT_TEMPLATE_DIR` are in the grid and in
/// **neither** name list: the first two are closed by pinning
/// `GIT_CONFIG_GLOBAL`, the third by a name of its own in
/// `REPLACEMENT_CONTROLS_REMOVED`, and their treated legs fail in the
/// measurement rather than in the name check. That is the half of the closure
/// that does not depend on the enumeration being complete, and this is where it
/// is witnessed doing the work.
#[test]
fn the_neutraliser_defeats_every_ambient_control_it_enumerates() {
    let tree = scratch("replacement-controls");
    let root = tree.path();
    let rows = hostile_replacement_environments(root);
    assert_eq!(
        rows.len(),
        12,
        "one row per mechanism, plus the combination"
    );

    let mut wrong: Vec<String> = Vec::new();
    let mut inert: Vec<&str> = Vec::new();
    for row in &rows {
        let name = row.name;
        let controlled = run_replacement_control_probe(row, Leg::Controlled);
        let attributable = controlled.code() == Some(0);
        if !attributable {
            wrong.push(format!(
                "`{name}`: the controlled baseline for this row is not \
                 replacement-live -- {} -- so nothing the treatment does below \
                 is attributable to the treatment",
                probe_outcome(controlled)
            ));
        }

        let treated = run_replacement_control_probe(row, Leg::Treated);
        match treated.code() {
            Some(0) => {
                if row.reach == Reach::EveryGit && attributable {
                    wrong.push(format!(
                        "`{name}` is not a control at all on this Git: the probe \
                         passed with it set over a controlled baseline, so the \
                         neutralised leg above it proves nothing"
                    ));
                }
                inert.push(name);
            }
            Some(code) if code == REPLACEMENT_DISABLED_EXIT => {}
            _ => wrong.push(format!(
                "`{name}`: the treated leg neither observed a live read nor a \
                 suppressed one -- {} -- and a setup that never ran is not \
                 evidence that this row suppresses anything",
                probe_outcome(treated)
            )),
        }

        let neutralised = run_replacement_control_probe(row, Leg::Neutralised);
        if !neutralised.success() {
            wrong.push(format!(
                "`{name}` survived the neutralisation: {}",
                probe_outcome(neutralised)
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "the enumeration does not hold on this Git: {wrong:#?}"
    );
    assert!(
        inert.len() < rows.len(),
        "no row is a control on the Git running this suite, so this grid \
         measured nothing at all"
    );
}

/// The control diagnostic redacts every indexed key, not only the indexed
/// values (PR #271, round 4). It printed each `GIT_CONFIG_KEY_<n>` whole, and
/// Git accepts a key of the form `url.https://<token>@<host>/.insteadOf`, so a
/// refused probe printed the token in that key into its panic message and into
/// CI's log. Every token here is synthetic, and each variable has its own, so a
/// leak names the variable it came through.
#[test]
fn the_control_diagnostic_prints_no_indexed_key_or_value() {
    // Each variable that holds a token: its name, its token, and its value.
    let carried: [(&str, &str, &str); 4] = [
        (
            "GIT_CONFIG_KEY_0",
            "synthetic-key-zero-token",
            "url.https://synthetic-key-zero-token@example.invalid/.insteadOf",
        ),
        (
            "GIT_CONFIG_KEY_11",
            "synthetic-key-eleven-token",
            "url.https://synthetic-key-eleven-token@example.invalid/.insteadOf",
        ),
        (
            "GIT_CONFIG_VALUE_0",
            "synthetic-value-zero-token",
            "https://synthetic-value-zero-token@example.invalid/",
        ),
        (
            "GIT_CONFIG_PARAMETERS",
            "synthetic-parameters-token",
            "'http.extraheader'='Authorization: Bearer synthetic-parameters-token'",
        ),
    ];
    let mut env = vec![("GIT_CONFIG_COUNT", "1")];
    env.extend(carried.iter().map(|&(name, _, value)| (name, value)));
    let output = refused_control_probe(&env);
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    assert_eq!(
        output.status.code(),
        Some(101),
        "the probe did not refuse its environment with a panic, so it printed no \
         diagnostic for this test to read"
    );
    for &(name, token, _) in &carried {
        assert!(
            !text.contains(token),
            "`{name}`'s token reached the diagnostic: the refused probe printed it \
             into its panic message, and so into CI's log"
        );
    }
    for &(name, _, value) in &carried {
        let redacted = format!("{name}=<redacted, {} bytes>", value.len());
        assert!(
            text.contains(&redacted),
            "the diagnostic does not say `{redacted}`, so it was never printed or \
             no longer says what was set: {text}"
        );
    }
}

/// Where the helper tells its parent which repository to inspect.
pub(super) const ID_UNREAD_RECORD: &str = "UPSTROKE_PR5A_ID_UNREAD_RECORD";

/// Set to make [`abort_probe_helper`] abort.
///
/// Guarded by a variable for the same reason [`id_unread_kill_helper`] is: the
/// item is `#[ignore]`, but a run with `--include-ignored` would otherwise
/// abort the whole test process.
pub(super) const ABORT_PROBE: &str = "UPSTROKE_PR136_ABORT_PROBE";

/// Set to make [`exit_one_probe_helper`] exit 1.
pub(super) const EXIT_ONE_PROBE: &str = "UPSTROKE_PR136_EXIT_ONE_PROBE";

/// Set to make [`exit_134_probe_helper`] exit 134.
pub(super) const EXIT_134_PROBE: &str = "UPSTROKE_PR292_EXIT_134_PROBE";

/// How long [`the_abort_oracle_separates_an_abort_from_an_exit_of_one`] waits
/// for each probe. A probe ends at once when it ends as its name says, so the
/// bound bounds a probe that does not, never a healthy one.
const PROBE_BOUND: std::time::Duration = std::time::Duration::from_secs(120);

/// Launch the probe `helper` with `switch` set, and return how it ended.
///
/// Through `run_kill_child_within`, so a probe still running at
/// [`PROBE_BOUND`] is killed and reaped there, and this fails naming it rather
/// than waiting on it (#292's review round 6: the oracle's test waited on its
/// probes without a deadline).
fn probe_end(helper: &str, switch: &str) -> std::process::ExitStatus {
    run_kill_child_within(helper, &[(switch, std::ffi::OsStr::new("1"))], PROBE_BOUND)
        .unwrap_or_else(|| {
            panic!(
                "the probe `{helper}` did not end within {PROBE_BOUND:?}, and was killed and reaped"
            )
        })
}

/// The abort oracle is tested, on every platform, against the ends it must
/// not accept (PR #136 pass 2, finding 2; #292's review round 5, finding 1).
///
/// The finding was Windows-shaped: there `died_by_abort` was a *negation* —
/// unsuccessful, and not the panic's 101. A negation admits
/// `process::exit(1)`, so changing only the Windows arm of `Injection::Kill`
/// from `abort()` to `exit(1)` left `a_kill_at_id_unread_aborts_before_the_id_is_recorded`
/// green there, and #292's kill witnesses passed over children that exited
/// 134 instead of aborting. **The Unix legs cannot see that mutation** —
/// measured: with `Injection::Kill` changed to `exit(1)`, that test fails on
/// Linux at the reviewed head as well, because the Unix arm names `SIGABRT` —
/// so Linux was never going to witness the repair through that test.
///
/// This one witnesses it everywhere, by testing the oracle rather than the
/// funnel: real children, one aborting, one exiting 1 and one exiting 134, and
/// the predicates applied to each. The negation the Windows arm was accepts
/// all three; `died_by_abort`, whose Windows arm now names the status an abort
/// exits with, and a comparison against a *measured* abort accept only the
/// abort. The abort is real, so a Windows whose abort ended with another
/// status fails the first premise. Each probe is launched with a deadline
/// ([`probe_end`]): one that does not end fails the test at [`PROBE_BOUND`],
/// killed and reaped, instead of holding it.
#[test]
fn the_abort_oracle_separates_an_abort_from_an_exit_of_one() {
    let aborted = probe_end("workspace_manager::tests::abort_probe_helper", ABORT_PROBE);
    let exited = probe_end(
        "workspace_manager::tests::exit_one_probe_helper",
        EXIT_ONE_PROBE,
    );
    let exited_134 = probe_end(
        "workspace_manager::tests::exit_134_probe_helper",
        EXIT_134_PROBE,
    );

    // The premises: each child really ended the way its name says.
    assert!(
        died_by_abort(&aborted),
        "the abort probe must abort: {aborted:?}"
    );
    assert_eq!(
        exited.code(),
        Some(1),
        "the exit probe must exit 1: {exited:?}"
    );
    assert_eq!(
        exited_134.code(),
        Some(134),
        "the second exit probe must exit 134: {exited_134:?}"
    );

    // What `died_by_abort` was on Windows until #292, written out and applied
    // here so the weakness stays demonstrated rather than described:
    // unsuccessful, and not the panic's 101. It accepts EVERY child.
    let windows_form = |status: &std::process::ExitStatus| {
        const PANIC: i32 = 101;
        !status.success() && status.code() != Some(PANIC)
    };
    assert!(
        windows_form(&aborted) && windows_form(&exited) && windows_form(&exited_134),
        "the negation accepts every end, which is the finding: {aborted:?} vs {exited:?} vs \
         {exited_134:?}"
    );

    // And the oracle does not, on any platform.
    assert!(
        !died_by_abort(&exited) && !died_by_abort(&exited_134),
        "`died_by_abort` must reject an exit of 1 and an exit of 134 on every platform: \
         {exited:?}, {exited_134:?}"
    );

    // Nor does a comparison against the measured abort.
    assert!(
        !same_end(&aborted, &exited),
        "an abort and an exit of 1 must not be the same end on any platform: {aborted:?} \
         vs {exited:?}"
    );
    assert!(
        same_end(&aborted, &aborted),
        "…while an abort is the same end as itself, or the comparison rejects everything"
    );
}

/// Whether two exit statuses are the **same end**, by value.
///
/// Not "both unsuccessful": that is the negation `died_by_abort` fell back on
/// for Windows until #292, and it accepts every failing exit there is. On Unix
/// an end is a signal or a code; on Windows it is a code. Two ends are the same
/// when those agree.
pub(super) fn same_end(left: &std::process::ExitStatus, right: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        left.signal() == right.signal() && left.code() == right.code()
    }
    #[cfg(not(unix))]
    {
        left.code() == right.code()
    }
}
