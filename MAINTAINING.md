# Maintaining upstroke

The operating contract for changes to the protected default branch, `master`. Repository rules
enforce the mechanical parts; the owner is responsible for the review evidence. It applies to
source, documentation, workflows, release machinery and this file.

## How a change lands

1. **Branch from current `master`** and keep the change to one coherent, independently revertible
   outcome. Conventional Commit title: `type(optional-scope): summary`.
2. **Open a draft pull request early.** The body has six sections — Summary, Scope, Validation,
   Review evidence, Risk and rollback, Review finding ledger — and
   `.github/scripts/validate-pr-body.sh` rejects anything else. Run it against your body before
   pushing.
3. **Run the nine-command baseline** (`CODING_STANDARDS.md` §2) before every push, then wait for
   the two required contexts: `upstroke-ci` (formatting, Clippy on three platforms, build-once
   `cargo-nextest` archives in `build-tests-linux`, `build-tests-macos`, and `build-tests-windows`
   feeding sharded test matrices `test-linux` [4 shards], `test-macos` [8 shards], and
   `test-windows-hosted` [16 shards on `windows-latest`], the MSRV matrix, and the five Bash gates
   on every push, merge-queue entry, and full-matrix pull request; on a pull request touching
   exclusively allowlisted non-Rust docs, finding records, or policy/shell-gate scripts,
   `classify` + `findings-gates` run the five Bash gates while the merge queue still runs the
   full native matrix, Repository rules) and
   `upstroke-pr-policy` (title, body sections, ledger). A
   branch behind `master` is not updated by hand to merge once the ruleset carries the merge
   queue (Repository rules): the queue builds the entry on `master`'s head and runs both
   contexts there (step 7), so update it only when the change needs what `master` gained.
   Until the ruleset carries the queue, the up-to-date requirement stands: a branch behind
   `master` is updated first and waits again, and the audit reports it as `behind-master`.

   **Build-once + `cargo-nextest` sharding (Linux 4, macOS 8, Windows 16).** Each target OS runs
   one `build-tests-*` job that installs the SHA-256-verified `cargo-nextest` release binary,
   compiles `--all-targets --all-features` once into a `.tar.zst` archive (including both
   `target/debug/deps` and `target/debug/build` via `.config/nextest.toml` so `crate_under_test()`
   fixtures resolve `libupstroke-*.rlib` across both classic and per-unit Cargo layouts without
   recompiling), captures the platform's host acceptance record and
   container capability observation once against that exact build, and uploads the archive for the
   platform's test matrix. Each shard downloads the prebuilt archive and runs
   `cargo-nextest nextest run --profile ci --archive-file ... --partition count:k/N` with zero
   compilation on test shards. On Windows, `build-tests-windows` asserts all three compiler
   identities (`cargo rustc`, PATH `rustc`, PATH `cargo`) match the pinned `1.97.1` toolchain, and
   each of the sixteen `test-windows-hosted` shards verifies PATH `rustc`/`cargo` match `1.97.1`,
   runs nextest directly via `Start-Process` (no `Tee-Object` pipe), fails if any `upstroke*`
   process outlives the shard, and enforces a per-shard floor of 107 passing tests
   (`16 * 107 = 1,712 >= 1,700`). `upstroke-ci` requires every build and test job on every full
   run (every push, merge-queue entry, and full-matrix pull request).

   Earlier history: from 2026-09-01 to 2026-11-20 the Windows suite ran on ephemeral self-hosted
   guests until their retirement on 2026-11-20; from 2026-11-25 to 2026-12-15 each hosted shard
   compiled independently (5 Linux, 12 macOS, 22 Windows) and partitioned libtest with
   hand-maintained `--skip` test-name prefix tables (with `RUSTC_BOOTSTRAP=1` `--report-time` on
   Windows).

   A Windows-only failure that does not follow the change is a test whose outcome depends on
   the runner, which is repaired in the test, not dismissed as the machine's.

   **Re-running CI past a red the change did not cause.** The operator may start a fresh CI run on
   the same branch tree (an empty commit, or the same head re-enqueued after a merge-queue ejection)
   without a ruling when all of these hold:

   1. One test failed, in one job, and any other job that did not pass was cancelled by GitHub
      without a runner or skipped because a `build-tests-*` job it needed did not pass; or no test
      failed and every job that did not pass was cancelled by GitHub (or skipped because a
      `build-tests-*` job cancelled by GitHub did not pass).
   2. A job with a failed test ended inside its time limit and, where its leg has a passing-test
      floor, met it.
   3. The diff (`git diff origin/master...HEAD`) changes no line other than comments in the failing
      test's module (for `a::b::tests::name`, `src/a/b.rs` and everything under `src/a/b/`) or in
      any fixture file the test file's `use` lines name, and does not change the failing job's entry
      in `.github/workflows/ci.yml`. The pull request is not the repair of that test.
   4. That test has not failed on this pull request before, unless the diff changes no Rust source
      or test input (`src/`, `tests/`, `effects/`, `build.rs`, `Cargo.toml`, `Cargo.lock`,
      `.cargo/`, `rust-toolchain*`, `.github/workflows/`) and the red matches the test and assertion
      of an open finding.
   5. This is at most the third re-run of this branch tree, counting every reason above.

   For every red re-run this way, the operator saves the job's log with ANSI escapes stripped and
   its SHA-256 and names the red in the body's `BASELINE`. When an open finding has the same test
   and assertion, the next findings pull request adds the sighting to it; otherwise it is filed only
   at P2 or above. A red on a run that gates nothing (a push to `master`, or a pull-request run after
   the head was enqueued) is recorded the same way. The branch tree is the tree of the pull request's
   head commit. What a run checks out also holds the `master` of the moment, so a later pass is
   recorded as the same tree's only on `findings/PROCESS.md` §10's terms.

   Anything else (two failures, a job at its limit or short of its floor, a red the diff can reach,
   a repeat that item 4 does not allow, or a red after the third re-run) keeps the pull request a
   draft and goes to a ruling, and the owner is told.

   **Repaired, not dismissed.** When one test has failed twice within 50 finished CI runs, its
   repair is queued as the next fix pull request and the owner is told. Re-runs past it continue
   meanwhile. A repair keeps the failing assertion; it does not retry, skip or weaken it.
4. **Frontier review on the green head.** Give the exact diff and head SHA to an independent
   frontier-class reviewer at the effort `scripts/lane.sh` (`effort_for`) sets (default
   `claude-opus-5-5` at `max` effort through `claude -p` per the 2026-12-15 owner ruling;
   alternative frontier providers such as `gpt-6.2-astra` through `codex exec` remain available by
   override), run by the owner's review driver against the pull request's own base. Default lens
   passes follow `scripts/lane.sh` (`lenses_for`): `feature/` branches run two passes (`frontier` +
   `regression`); all other ten lanes run a single `frontier` pass (extra lenses remain opt-in).
   `lenses_for` refuses unknown lanes non-zero, while external box drivers that must not source
   untrusted pull-request code mirror the table statically and fail closed to `frontier` +
   `regression` on unknown branch prefixes or lookup failure. Allow at least 90 minutes per pass
   and stream the output; a timeout, transport failure or missing verdict is not a pass. Record in
   the body: implementation model and effort, reviewed head SHA, reviewer model and effort,
   transport and wall-clock limit, and a durable link to the verdict as written (the driver posts
   it to the pull request as one SHA-bound comment).
5. **Triage every finding.** The author babysits the pull request until it lands:
   - A finding that is **relevant to the change** and a **serious P1** (below) — or any
     `security-trust` P2 or P3 (owner rulings, 2026-12-15 and 2026-12-22) — is fixed, and the
     repaired head gets a fresh pass. For any finding reported in the newest review comment, a
     `security-trust` P2 or P3 (whether flagged by the review JSON or by its ledger row, including
     a review P3 whose row escalates it to `P0`/`P1`/`P2` `security-trust`) blocks
     `scripts/pr-ready-audit.sh` regardless of disposition (`open-P0:<id>` / `open-P1:<id>`,
     `open-security-P3:<id>`, or `open-security-P2:<id>` in `P0–P1` lanes and `open-P2:<id>` in
     `P0–P2` lanes) — never auto-`deferred`, never auto-`accepted-risk`, never `MANUAL`, and never
     `NEEDS-ATTEST`. For findings omitted from the newest review comment, the audit's full-ledger
     scan blocks every unfixed (`disposition != fixed`) `security-trust` row, while skipping `fixed`
     rows (it does not compare each row's reviewed SHA against the newest review's SHA — see the
     multi-lens limit under Repository rules).
   - **Any other P3 is not recorded** (owner ruling, 2026-12-22): no ledger row, no file, no fix
     and no new review, even when it carries a failing test, reproduction or mutation witness. The
     audit drops it when the review JSON gives it one of the seven non-`security-trust` categories
     and no ledger row raises it. Two kinds are not dropped. A `MUST` deviation is fixed (below). A
     P3 whose review names no category cannot be shown to be harmless, so it waits for a person
     (`MANUAL`, `manual:P3-without-category:<id>`), whatever row or file it has, and one carrying a
     witness is fixed.
   - A relevant P1 or P2 that is not serious (and not `security-trust`) is fixed at the author's
     discretion or logged as tech debt: a ledger row with a stable id, an honest failure sequence,
     and disposition `deferred` or `accepted-risk`:
     - **Non-`security-trust` P2 `deferred` / `accepted-risk` (owner ruling 2026-12-15):** in lanes
       whose `must_fix_for` is `P0–P1` (`feature`, `refactor`, `ci`, `gate`, `docs`, `findings`,
       `fix-p0p1`), an unwitnessed, non-`MUST` P2 that BOTH the review JSON and the ledger row
       classify in one of the seven non-`security-trust` categories may be `deferred` or recorded
       `accepted-risk` without the owner's read **when filed once under `findings/`** (0 files
       blocks as `no-file:<id>`, keeping deferred and accepted P2s tracked in the open queue and
       release tech-debt sweep). An uncategorised review P2 recorded `deferred` or `accepted-risk`
       goes to `MANUAL` (owner's call, because without a review JSON `category` the audit cannot
       prove it is not `security-trust`), a `security-trust` P2 blocks as `open-security-P2:<id>`
       in `P0–P1` lanes (and `open-P2:<id>` in `P0–P2` lanes), and a P2 in a `P0–P2` lane
       (`standards`, `fix-p2`, `bulk-fix-p2`, `fix-p3`) blocks as `open-P2:<id>`.
     - On a `deferred` or `accepted-risk` row, a severity mismatch blocks as
       `severity-mismatch:<id>`, and for a P2 a category disagreement between review JSON and
       ledger row blocks as `category-mismatch:<id>`. A witnessed or `MUST` P2 is still fixed.
   - A finding that is **not relevant to the change** — pre-existing, out of scope, or against an
     unswept file under a transitional standard (`standards/SWEEP.md`) — is logged the same way or
     `rejected` with the reason, and blocks nothing, **except** that `scripts/pr-ready-audit.sh`
     still blocks any review- or row-tagged `security-trust` P2 or P3 (and any unfixed
     `security-trust` ledger row) regardless of disposition (an out-of-scope or disproved
     `security-trust` finding — for example on a `findings/` branch that cannot edit source, or a
     disproved `rejected` row — requires explicit owner triage to either fix on a branch that may
     edit source or record and merge manually).
   - Two rules outrank the label. A `MUST` deviation in materially touched code is fixed at any
     severity, or the standard is amended by reviewed change. A P0, P1 or P2 carrying a failing
     test, reproduction or mutation witness is fixed. Either may be `rejected` only by a row
     showing the evidence invalid: a `MUST` the code does not breach, a witness that does not
     reproduce on the head.

   **Every `deferred` or `accepted-risk` finding gets its own file, and the file is deleted when it
   is resolved.** One file per finding, never one per pull request and never one per review pass: a
   pass that returns six deferred findings produces six files. Severity leads the filename so
   `findings/` sorts worst first and an `ls` is the tracked open-finding queue; name and shape them
   as `findings/README.md` states. A finding fixed before merge needs no file: the body's ledger row
   is its permanent record. The same ledger up to 2026-09-04, closed to new sections, left master on
   2026-11-24 and is read at `48f2af7a:reviews/FINDINGS.md` since; its section numbers are cited from
   source and design and do not move.

   A repair-only push after a pass that found no serious P1 and no `security-trust` P2 or P3 needs
   no second pass: the owner reads `git diff <reviewed> <head>`, confirms it contains those repairs
   and nothing else — never a workflow, gate script or validator edit — and says so in the body. A
   push that only adds findings keeps the review: each of its commits, merges aside, adds regular,
   non-executable `.md` files under `findings/` with plain ASCII names and changes nothing else, and
   no added name, upper and lower case aside, is in `findings/` at the branch's merge base. Any
   other change to the ledger needs no new pass after a pass that found no serious P1 and no
   `security-trust` P2 or P3, but it needs a read: the owner, or the agent the merge is delegated to
   under step 7, reads `git diff --word-diff <reviewed> <head>`, and the merge base's version of any
   name used again, confirms what changed, and records it in the body. The ledger is everything
   under `findings/` except `README.md` and `PROCESS.md`, plus the old `reviews/FINDINGS.md` and
   `reviews/findings/`. Neither push repairs a finding recorded `fixed`, except as the next
   paragraph allows. A conflict-free merge of `master` that leaves `git diff master...HEAD`
   byte-identical with CI green on the merged head and no gate edited by the pull request keeps the
   review as well. A gate here is any instrument step 7 describes. An edit to a path on step 7's
   list, or to `.github/`, `.config/`, `Cargo.toml`, `clippy.toml`, `src/effects.rs` or
   `src/rundir/scratch_tree.rs`, always counts, and the audit checks for it; whoever merges answers
   step 7's question for every other path. Record both SHAs, and for the merge-in both base SHAs and
   the diff hash before and after. Anything wider, those two documents and the rest of `reviews/`
   included, is a new change and is reviewed again. A panel-reviewed checkpoint candidate is the
   exception: any head movement re-runs every seat.

   **A fix confined to the pull request's own text needs no further pass.** After a pass that found
   no serious P1 and no `security-trust` P2 or P3, a P3 whose review names no category — or, on a
   `findings/` branch, a non-`security-trust` P2 — whose failure ends in a false or stale statement
   in the pull request's own text (a sentence of its body, a ledger row, or a file it adds or
   changes under `findings/`) may be fixed in that text and recorded `fixed`, on these terms. The
   fix corrects, narrows or deletes what the finding names, and every other sentence of the body or
   of this pull request's finding files that states the same thing; it adds no claim of its own.
   Every corrected fact a command can produce — a count, a SHA, a run, job or test name, a path, a
   number read from a log or a test — is produced again on the head being merged, and the command
   and its result are recorded in the body; a witnessed finding's witness is run again the same way.
   The head moves, if at all, only by commits confined to `findings/`, and the owner, or the agent
   the merge is delegated to under step 7, reads `git diff --word-diff <reviewed> <head>`, confirms
   it holds those corrections and nothing else, and says so in the body. The body's commit count,
   delta commits and reviewed head are taken from `git` on the head being merged, after its last
   push. A fix that needs anything else — code, a test, a workflow, a note or a rule document, or a
   claim no command or cited source settles — is a repair under the paragraph above, or is filed; a
   sentence a pass of this pull request has already found wrong once is corrected only from a source
   the body cites by file and line, or deleted. Until `scripts/pr-ready-audit.sh` reads such a row,
   it reports `fixed-but-head-unmoved:<id>` for it, or `witnessed:<id>` for a witnessed one; the
   enqueue may pass exactly those lines, for exactly the ids the body names as fixed in its text,
   and no other blocker.
6. **Record the pass as written.** A `CHANGES_REQUIRED` whose findings all landed as repairs or
   ledger rows is recorded as that verdict with each disposition, never as a pass. When the merged
   head differs from the reviewed head, list the delta commits and what verified each. Re-run
   `validate-pr-body.sh` from the default branch against the live title and body.
7. **Enqueue for merge** (`gh pr merge --merge --auto`, or the audit's `--enqueue`; both need
   auto-merge enabled on the repository, which the owner turns on together with the queue rule)
   once every conversation is resolved and both contexts are green on the head being merged.
   With the merge-queue rule in the ruleset (Repository rules), the queue builds a merge commit
   of that head onto `master`'s head plus any entry ahead of it, requires both contexts on that
   commit, and lands exactly the commit they passed on; an entry whose contexts fail leaves the
   queue and the pull request says why. Until the rule and the setting exist, the merge is the
   owner's merge commit on a head whose own contexts are green, as before. Enqueueing, or that
   merge, is the owner's attestation that the evidence is real and the
   merged head is accounted for: reviewed directly, or separated from the reviewed SHA only by the
   deltas step 5 allows. **The owner's delegation of that act is standing, not written per pull
   request** (2026-09-12): the agent doing the work on a pull request that has reached this state
   enqueues it without asking, as the owner's act rather than as its own, and the body records that
   the merge was made under standing delegation and by which agent. What must be true before the
   merge is untouched — this step's own preconditions, step 4's review on the green head and step
   5's triage bind exactly as they did; what has gone is the occasion on which the owner authorised,
   one pull request at a time. **The standing form reaches a pull request only where nothing in its
   diff can change what a required check runs, or how it judges what it ran, and nothing in its diff
   amends this rule.** Two limbs, and a pull request clears both or it does not have the standing
   form.

   **The first limb is a property of a change and not a location in the tree**, so it is asked of
   the diff rather than matched against a list of directories. Of each changed path: *were this file
   written to deceive, could a required check report success without having done its work?* What
   settles it is **what the file governs, not what kind of file it is**. An **instrument** is code
   or text that decides whether *other* changes are permitted: the gate scripts, the CI-contract
   tests, and the lint, toolchain and runner configuration a check is handed. A **subject** is what
   is being changed together with whatever asserts against it — the source a test judges, prose a
   gate reads to check against the tree, **and the change's own regression tests**. **A `yes`, or an
   honest *I cannot tell*, leaves the pull request with the owner** — or with a delegation the owner
   wrote for that pull request, the written per-pull-request form kept for exactly this case and
   disclosed in the body as it always was. The dated exception at the end of this step reaches some
   of the changes that get a `yes`, and none that get an *I cannot tell*.

   **That line is not "is it a test", and it is not "can its assertions be edited".** Both are true
   of every test in the tree, so a rule resting on either takes the whole repository with it. It is
   what the assertion is *about*. `no_repository_file_overrides_what_ci_compiles_or_runs`
   (`src/effects/tests.rs`) asserts a fact about the repository's own CI configuration — that no
   toolchain file or Cargo config outranks the workflow, and that `Cargo.toml` declares no workspace
   — so weakening it changes what *every other* pull request may land, and it is an instrument.
   `only_the_line_builder_introduces_terminal_layout` (`src/util/terminal.rs`) asserts a fact about
   the product — that control characters in interpolated data are made visible — so weakening it
   breaks `terminal.rs` and reaches nothing outside it, and it is a subject. Both are tests, both
   have assertions that decide a required check's exit status, and both can be edited to accept a
   regression; those three facts are shared, which is precisely why none of them can be the
   criterion.

   **So an ordinary fix carrying a regression test is a subject, and the standing form reaches it.**
   It has to: the Review finding ledger contract below demands that test — *every code defect fixed
   in the pull request gets a regression test that fails on the first-bad shape* — so a rule that
   read the required test as gate control would send every product fix in the repository back to the
   owner. That is not a carve-out from the delegation, it is a repeal of it.

   The paths known to be on the wrong side of that line, **as examples and not as the set**:
   `.github/workflows/`, which is what a required check is; `.github/scripts/`, the gate scripts
   themselves; `scripts/`, because `.github/scripts/test-pr-ready-audit.sh` sources
   `scripts/pr-ready-audit.sh`, which sources `scripts/lane.sh` and runs
   `scripts/pr-review-parse.py`, so an edit confined to `scripts/` can make that gate skip every
   fixture and exit `0` with the gate file byte-identical; `.cargo/`, `rust-toolchain.toml` and
   `rust-toolchain`, which rebind the compiler every leg runs and the runner every compiled test
   harness is handed to — a root `.cargo/config.toml` binding `runner` has Cargo hand each harness
   to a wrapper that exits zero, so `cargo test --all-targets --all-features` exits `0` having
   executed nothing; `Cargo.toml`'s `[lints]` block, which is what makes
   `cargo clippy -- -D warnings` deny `.unwrap()`, `.expect()`, `panic!` and six more; the
   CI-contract tests under `src/effects/`, which refuse exactly those files; and the effect
   allowlists under `effects/` —
   `allowlist.toml`, which decides where a governed lint may be allowed at all, and `wrappers.toml`,
   both read by that same census. **That list is not closed, and a pull request is not cleared by
   missing every entry on it.** It has twice been written down as though it were closed and twice
   been broken by a review, the second time by two paths nobody had listed. There is no third list;
   there is the question above.

   **The second limb is this rule itself.** A pull request that rewrites the delegation rule, or the
   review and triage this document requires before a merge, changes no gate and no pass criterion:
   the first limb answers *no* and would pass it through under the standing form. It could then say
   that standing delegation reaches gate changes, and the next pull request rides the amended policy
   with no owner ever reading a gate diff. **So an amendment to those words is the owner's, or
   carries a delegation the owner wrote for that pull request**, whatever the first limb says of its
   paths. The sites are this step, the trust boundary under Repository rules, `CLAUDE.md`,
   `AGENTS.md` and `findings/PROCESS.md`, and the requirement covers step 4's review and
   step 5's triage — the preconditions the standing form was built on top of. **This is not another
   entry on the list above.** That list is paths whose contents change what a check *does*; this is
   text that defines the delegate's own authority. They are different kinds of thing, and folding
   them together would make the list read as closed again, which is the failure two earlier rounds
   already produced. Nothing enforces this limb, and it is worse served than the first: no required
   check reads this rule at all. Required checks do read these documents, by name and without it:
   `export::tests::review_finding_ledger_uses_canonical_category_tokens` `include_str!`s this file
   and checks that three backticked category tokens occur somewhere in it and their underscore
   spellings nowhere, a substring check on the whole file and not a pin on the ledger's vocabulary;
   `validate-pr-ledger-evidence.sh` searches every tracked text file for each identifier a ledger
   row cites, so an edit to any of the four can turn `upstroke-pr-policy` red though it names none.
   A filename search cannot close the set of a file's readers, and none of them reads what this
   rule means.

   Which side a pull request falls on is read off its diff, not off its branch prefix, and reading
   it is the delegate's duty: **no check enforces this**, which is filed as
   `PR274-NOTHING-ENFORCES-THE-GATE-CONTROL-EXCEPTION`. A property is what an eye can apply to a
   path nobody wrote down, and a list is not; that is the whole reason the rule is written as one,
   and why the unsure case goes to the owner rather than through. **A delegation written for a class
   of pull requests does not satisfy the exception, however it is worded**, the dated exception at
   the end of this step being the only one. One covering, say, every
   P1 fix is written before the pull requests it covers exist, so it cannot be the occasion of a
   read of any of their diffs: it satisfies the standing form and not this, and one that says in
   terms that it reaches pull requests which change what the checks run reaches none of them
   either, because the words do not supply the read. The cost of saying so is real and is named here
   rather than discovered: a fix whose whole value is putting a guard into a gate goes back to the
   owner, who merges it or writes a delegation for that pull request. Nothing written outside this
   rule lifts that cost, and an amendment to this rule is the owner's act under the second limb.
   Never push to `master` directly. Delete the branch.

   **Dated exception for stricter checks and needed entries, until 2 January 2027 at 24:00Z.** The
   owner approved it by number, with the pull request that wrote it here, and it ends by itself.
   Until then it also qualifies every sentence in this document, `CLAUDE.md`, `AGENTS.md` and
   `findings/PROCESS.md` that leaves such a change with the owner. It lifts the bar on a class
   delegation for the first limb only, and only where every change to a first-limb file, each by
   itself with the comments and line breaks that belong to it and never on balance, does one of two
   things. Either it makes a check stricter: everything the check refused before is still refused,
   and nothing is removed from what it covers. Or it adds the entry that this pull request's own new
   code needs, for exactly that code: no wider pattern, no lower minimum, and no maximum raised by
   more than that code itself adds. Nothing added or widened in `effects/allowlist.toml` qualifies,
   because a row there frees a whole file.

   The bar stands because words written before a diff exists cannot supply a read of it. Here two
   fresh readers supply that read on the final head: `gemini-4-neon` at `xhigh`, and a Claude
   session that neither reviews nor leads the pull request. Neither wrote or repaired any of the
   change. Each reads the whole diff against every condition here and writes the result into the
   pull request with its model and the head's SHA. One doubt from either, *I cannot tell* included,
   leaves the pull request with the owner. Any later change voids both reads.

   The exception never reaches the second limb or any other merge, review or triage rule, in prose
   or script, itself included; a change that loosens, skips or removes a check, for new code too;
   workflow permissions, environments or secrets; who may approve; a release or the release
   workflow; anything that can spend money or change a spending limit; a deletion outside the
   repository, or code that makes one, other than a temporary folder that the same test has made, by
   that exact path; or a pull request that leaves open, which means unrepaired, a security finding
   that a review raised on it, or makes one already on file worse. For the last of these both
   readers check the findings filed on the first-limb files it changes, and write down which they
   looked at; an older one that the change does not affect does not count.

   Everything else this document requires stays, and the body says that the merge used this
   exception. It reaches no merge outside the merge queue. Nothing enters the queue under it after
   20:00Z on 2 January 2027, and a pull request that is not on `master` by 24:00Z is taken out of
   the queue and goes back to the owner. The owner gets a daily list of what merged this way, with
   the changed lines.

### Serious P1

A finding is a serious P1 when its failure sequence is concrete on the current head and reaches at
least one of:

- a `DESIGN.md` §4 invariant;
- the trust boundary, the merge or release machinery, or a gate change that misstates what the
  gate enforces (`security-trust`);
- durable state: the event log, replay, or anything that makes a recorded run unreproducible or
  corrupt;
- loss or corruption of data in a user repository — the engine owns git;
- a legal or licensing defect.

The reviewer's label does not decide this; the owner classifies, and a P1 whose failure needs
speculative preconditions is reclassified down with a ledger row saying why.

### When a pull request may be looping

Repair rounds are not free. A push waits on both required contexts, and a repaired serious P1 costs
another frontier pass under step 5. They also do not always converge. Two signals say a pull
request may be looping rather than converging, and each obliges the author to say so.

**This subsection never overrides step 5.** Neither signal withdraws a fix, closes a pull request
or decides anything by itself. When one appears, the author writes in the body that it has
appeared, what the evidence is, and why the pull request should continue — or proposes narrowing it
or closing it. Raising a signal is the author's, the moment it appears, and not the reviewer's to
keep finding: step 5 makes the author responsible for the pull request until it lands, and that
responsibility includes saying when it may not. Narrowing is the author's too, and the findings on
a narrowed pull request are triaged under step 5 exactly as before. Closing a pull request that has
already had a review pass is the owner's; the owner may delegate that closure in writing, for that
pull request, to the agent doing the work on it, and the delegation is disclosed with the closure.
This is said here because nothing else in this file assigns it.

**The premise looks disproved.** Every change is made for a stated reason, and a review or a CI run
can put that reason in doubt: the failure it was meant to fix happens again on its own head, the
measurement it rested on does not reproduce, the cause it named looks not to be the cause. Say so,
and say what the evidence does not establish as well as what it does. A message is not a defect and
two faults print one sentence, so a recurrence is worth exactly its fingerprint — the same test
failing the same assertion for the same reason, or the change's own mechanism measured and shown
not to have fired, is evidence; a shared label is not, and neither is one red run of a test already
known to fail under load. Then say which the pull request is: still converging on the defect it
names, narrowed to the part that stands on its own, or finished, with what it learned kept as
findings and the question it was answering re-opened. A narrowed pull request is retitled; step 6
re-validates the live title, and a title still naming a withdrawn fix is the next finding.

**A pass finds a P1 in machinery an earlier round of this pull request added.** Any earlier round,
not only the last one: a defect that takes two passes to surface is the same loop moving more
slowly. Say that too, and say why the next repair converges where the earlier ones did not — what
the defect in the repair was, what the fix is, and what test holds it. An inverted condition with a
regression test is not the same animal as a third round of machinery invented to keep the second
round's machinery safe, and which one it is shows only when someone writes it down. When it is the
second, the smaller change is the one to propose: keep what has survived a pass, drop the machinery
those rounds invented, and record what it was for as a finding carrying its proposal.

Neither signal is a licence to abandon a real defect. A relevant serious P1 is fixed and
re-reviewed under step 5 whatever the signals say, and what a narrowing drops is preserved where
step 5 puts tracked open findings: one file each under `findings/`, saying what the change that
takes it up should do. A pull request that does not merge carries nothing into the tree by itself,
so those files land through a change of their own. What a signal costs is a paragraph. A loop
neither signal catches is still a loop, so these are a floor and not a detector.

PR #125 is the pull request this subsection was written from; `48f2af7a:reviews/FINDINGS.md` §49 is its
record.

### Tech debt sweeps

Tracked open findings under `findings/` are swept, not forgotten, at three points: before any
release tag or crates.io publish, where every tracked open row in `findings/` is re-triaged and the
release notes name what ships open from that queue; at each integration checkpoint merge; and on
owner call. A sweep fixes a row, re-accepts it dated, or converts it to a tracked follow-up; a row
re-accepted twice carries the owner's dated note saying why it stays.

**One-time retirement on 2026-12-20.** The owner accepted the risk of retiring all 253
non-`security-trust` P3 records present at `c19318639b0d57eb6501765f727a3e6a8c653cee`.
For this snapshot alone, severity and category determine eligibility. Each review checks every
deletion against the filename and frontmatter at that commit.
The pull request lists every retired ID and requires direct owner merge. The six
`security-trust` P3s and all higher-severity findings remain in the queue. Retirement changes
tracking only. It leaves evidence, pending decisions, mandatory standards, recurring failure
repairs and release obligations (*Release contract*) in force.

### Review finding ledger

Every actionable finding, except a P3 that step 5 does not record, gets a stable id and one row in
the pull request's ledger:

- severity `P0`–`P3`, the full reviewed SHA and `path:line`, and a concrete `A -> B -> failure`
  sequence;
- provenance: `pre_existing`, `introduced_by_feature`, `fix_regression`, or `undetermined`;
- category: `correctness`, `crash-consistency`, `security-trust`, `portability`, `liveness`,
  `performance`, `compatibility`, or `docs-contract`;
- first-bad commit where history can establish it, and any earlier finding id when it recurs;
- the named regression test or documented deterministic guard, and a disposition: `fixed`,
  `rejected`, `deferred`, or `accepted-risk`.

Provenance explains where a defect came from; it does not make it less real. Every code defect
fixed in the pull request gets a regression test that fails on the first-bad shape. Keep fixed and
rejected rows: the ledger preserves why, not only what remains open.

`validate-pr-body.sh` enforces the header and tokens. `validate-pr-ledger-evidence.sh` resolves
each row against the exact head: the reviewed SHA must be an ancestor, the path and line must exist
at that commit, and every backticked regression or guard identifier must occur in tracked content.
Bind rows to the first integrated commit, never to a lane commit that was later cherry-picked.
Change a validator and its fixtures in the same pull request as any schema change.

Slices of a long-running design land as pull requests into their integration branch under the same
steps; the integration branch's own pull request into `master` is reviewed once more, on the head
that merges. There is no integration branch today: the parallel-execution design's
`codex/parallelism-design` was deleted once its slices had landed, so standing another one up means
adding its name to both workflows' branch lists and to the gate that pins them in one change.
Merge commits only, everywhere: a rewrite orphans every ledger row bound to a replaced SHA.

## Repository rules

The default-branch ruleset requires a pull request, `upstroke-ci` and `upstroke-pr-policy` on
the current head, resolved conversations, and merge commits only; it blocks deletion and
non-fast-forward updates and has no bypass actor. The merge-queue contract is this: every merge
goes through the queue, which builds each entry on `master`'s head plus the entries ahead of it,
requires both contexts on that entry, and lands exactly the commit they passed on, so a branch is
never required to be up to date on its own. The queue merges only non-failing entries (the rule's
grouping strategy is all-green, never head-green): `pr-policy.yml` validates the one pull request
an entry's queue ref names, so an entry whose own contexts failed must leave the queue rather
than ride out under a later entry's green. The workflows and the audit below implement that
contract; the ruleset adopts it as the owner's act once the contract is on `master`, by adding
the merge-queue rule with merge method merge and all-green grouping, and removing the up-to-date
requirement the queue makes redundant. Until then `merge_group` never fires, the up-to-date
requirement stands, and step 7 is the owner's merge commit on a head whose own contexts are
green; auto-merge is enabled on the repository in the same change as the queue rule. A tag ruleset on `refs/tags/v*` blocks updates and deletions
with no bypass. Required-check names are API: to rename one, land the replacement, observe it on a
pull request, update the ruleset, then remove the old requirement. The workflow trigger contract
is fixed too: `ci.yml` runs on `push`, `pull_request` (`types: [opened, synchronize, reopened]` —
omitting `edited` because workflow-level concurrency cancels in-flight runs before job `if:`
evaluates, so PR title/body edits re-run `pr-policy.yml` without cancelling or repeating full CI on
an unchanged commit; because GitHub also emits `edited` on base-branch retargets, a PR retargeted
to `master` receives `upstroke-pr-policy` only and fails closed on missing `upstroke-ci` until a
push or close/reopen triggers a fresh CI run) and `merge_group`, and `pr-policy.yml` on
`pull_request` (including `edited` and `ready_for_review`, with `cancel-in-progress: false` so
back-to-back edits and ready transitions queue instead of cancelling an in-flight check) and
`merge_group`, each with the branch
list exactly `[master]` and nothing else. On `pull_request` events, `ci.yml` runs a fail-closed
`classify` job (`.github/scripts/classify-ci-paths.sh`): as the narrow exception to running
every native Rust/OS leg pre-review, when every changed path in the diff is in the strict
allowlist (regular 100644 top-level finding records `findings/P[0-3]_*.md`, modified-only core docs
excluding `README.md` with `MAINTAINING.md` mirrored by `test-docs-consistency.sh` C7,
`standards/*.md` excluding deletion of `02_standards_automated_baseline.md`,
design docs excluding the three Rust-compiled files
`design/15_design_event_log_resume_run_layout.md`, `design/25_design_export_decisions_schema.md`,
and `design/27_design_capacity_protocol.md`, or regular `scripts/*.{sh,py}` /
`.github/scripts/*.sh` excluding `classify-ci-paths.sh` itself — never symlinks, executables on
markdown, Windows reserved device names, `.github/workflows/*`, `fixtures/*`, or Rust files),
`findings-gates` (emitting `mode=findings_only` for check-name stability) runs all five shell gates
in place of the Rust compile and OS test jobs while
`upstroke-ci` (`merge-gate`) still publishes the required check. On `merge_group`, `push` to
`master`, and every other `pull_request`, all native CI legs remain strictly required. A
branch list is matched against the base a pull request targets, so both contexts reach every pull
request opened, pushed, or reopened against `master` and every queue entry (a PR retargeted to
`master` gets `upstroke-pr-policy` immediately and requires a push or close/reopen for
`upstroke-ci`), and a pull request targeting any other branch
receives neither and, if they are required there, waits on checks that never arrive.
`test-docs-consistency.sh` pins the two workflows against its own copy of that list; it does not
read this file, so changing the contract is a change to this file and to the gate together.

Every head branch is in the vocabulary `.github/scripts/validate-pr-branch.sh` enforces, checked by
`upstroke-pr-policy` on each pull request and each queue entry. `feature/`, `refactor/`, `docs/`,
`standards/`, `ci/`, `gate/` and `findings/` take a lower-case name whose words are joined by single
hyphens; `findings/` is for a pull request that touches `findings/` and nothing else, and
**that limit is checked against the diff**: the changed paths between the merge base and the head
are handed to the validator, and a `findings/` branch carrying a path outside `findings/` is
refused with the paths named. It is what makes that prefix's low-effort review safe, and an empty
changed-path listing is refused there too — a pull request that changes nothing files nothing.
**A file any pull request adds or renames under `findings/` is a finding**: its name starts
`P0_`–`P3_` and its frontmatter `severity:` is one of P0–P3, or the pull request is refused. The
directory's own `findings/README.md` and `findings/PROCESS.md` are the one exemption, by exact
path: they are not findings, and a move of the whole directory adds or renames both. Only what
the diff **adds or renames** is checked, so a name already on `master` never turns another pull
request red. `.github/scripts/changed-in-range.sh` builds both listings, because nothing below the
validator's audited region may run a command or open a file.
`fix-P<n>/` takes `<category>_<description>` and must name exactly one finding filed under
`findings/`, for `n` in 0–3. `bulk-fix-P<n>/` takes a hyphenated name and carries a batch of
them, for `n` in 2–3; P0 and P1 are never batched. The two are separate prefixes so that each one's
rule is exact: a single-finding branch resolves to its file and a batch names none. The finding is
looked for **anywhere in the pull request** and not at its two ends: the **merge-base** tree, the
head tree, and every commit between them, and only a regular file is a finding. Repairing a finding
deletes its file, so a pull request that has done its job carries none at the head; one that files
the finding it repairs carries none at the branch point; and one that files it in one commit and
repairs it in the next carries none at either end, which is the single-pull-request path the absence
of `fix/` depends on. The boundary is the merge base and **not the target branch's current head**,
which keeps `master` merely advancing out of the verdict — but **it does not make the verdict a
function of the head**, and nothing does. The merge base moves as soon as `master` absorbs a commit
the branch also carries, and a name that was ambiguous can resolve with no push to the branch. That
is the right answer rather than a hole: whether a description picks out one finding or two is a
property of **the ledger**, which other pull requests legitimately change, and what the check
answers is whether the name resolves to exactly one filed finding in the listings it is handed.

**A check that cannot see its input refuses; it never decides that it saw nothing.** The listings
the check is handed are the merge-base tree, the head tree and the pull request's own commits, and a
maintainer running it by hand may hand it a working tree's `findings/` directory instead.
Whichever form, an input that cannot be read — an unreadable file, a stream that fails part-way, a
directory that cannot be listed, an index or a repository git cannot read — is a **refusal** and
never an empty set, because a candidate set that silently narrows turns an ambiguous name into an
accepted one. Only "there is no repository here" falls back to the filesystem: metadata that is
missing is not metadata that cannot be examined, and a `.git` file that names a gitdir git will not
resolve — or holds a NUL where a `gitdir:` line should be — is the second of those. Every external
probe, every file read and every directory listing in `validate-pr-branch.sh` goes through three
audited helpers, and all three now obtain their bytes from **one capture primitive**: it opens its
own destination and takes the open's status, runs the producer and keeps the producer's status, reads
both private copies back as far as the sentinel byte it wrote, and hands nothing over unless all of
that held. Each of those four was a round's P1 on its own — a helper that checked three of them
reused the previous capture's bytes when its destination would not open, and one that took its names
from a glob after a separate command's exit 0 read an unreadable directory as an empty one. Owning a
file establishes nothing about reading it, and a successful producer establishes nothing about a
successful read. Below the audited region `test-pr-policy.sh` **lints** the rest of the file against
an **allowlist** — a command may only be a shell builtin from a short list or a function the file
defines, and of the audited region's functions only the three helpers, not the primitive they share;
nothing may redirect from a path, and a backtick is refused — because five rounds of
closing unsafe calls one at a time produced more of them each round, and the ban list that replaced
those cases was itself walked past by an assignment prefix, a `command --`, and a reader it did not
name. **That lint is best-effort and it is not a guarantee.** It is a text scan over one file, and a
text scan cannot bound what a file does: it was walked past in three consecutive review rounds of
#251, each time by a construct nobody had listed, the third a command substitution inside arithmetic
that its arithmetic rule deleted before the command scan read it. It is aimed at mistakes made in
good faith, such as git called directly or a file read with `<`, and not at an author set on getting
past it, and some constructs written in good faith get past it too. The misses found so far are
listed in the gate and tested there in both directions — the lint passes each, and bash run on each
reaches git or lists a directory — and that list is what has been found, not all there is. **The
guarantee that is real is the audited region: a stated number of lines, few enough to read whole,
and every edit to it is an edit under `.github/scripts/`, which the first limb of step 7 leaves with
the owner.** The rest of the file is read as any diff is read, with the lint beside the reading and
not in place of it. The gate caps the region at 250 lines, comments included; the cap bounds that
number and nothing else, and it is fenced accordingly. It has moved once, from 200 to 250, in the
#251 commit that also grew the code it admitted; the raise is kept, with its reason stated beside
the cap, because moving comments out would bring the region back under 200 with no code touched and
restore the number without restoring what there is to read. **A pull request that raises the cap
again states its reason in its body and is not the pull request that grows the region.** No check
enforces that fence; a raise is an edit to a gate script, which the first limb of step 7 keeps out
of standing delegation and with the owner.

**A directory handed in as a listing is answered out of git's records, not out of the checkout.**
The directory form locates the repository and the path within it and then reads `git ls-files -s`
alone: which names are there, and what each one is. Nothing about the working tree is consulted for a
path git records anything at, under or above — not `-d`, not `-e`, not `-L`, not a glob, and never
the bytes of a file the checkout materialised. That is what makes the two ways in one code path from
the index down, so the equivalence below holds by construction: a committed symlink named like a
finding is a `120000 blob` to both; a sparse checkout's excluded finding is an index entry and a tree
entry; a `findings` the checkout renamed and replaced with a link is still the directory the index
records; and a link materialised under `core.symlinks=false` — git's own setting, and what it uses
wherever a link cannot be made — is never read as a listing, which is how one was made to invent a
finding nobody had filed. A listing path is reduced to its components before it is judged, so
`findings`, `findings/`, `findings/.`, `<repo>//findings` and
`<repo>/./findings` are one listing and answer alike, and the path the index is asked about is built
from **those** components and never from where the filesystem takes them; a `..` after a named
component is refused rather than guessed at. The work tree's root is matched against those components
by inode, so a link above the repository costs nothing — but the path **through** that root is
matched by recorded mode, because an inode comparison cannot see one: a directory committed as a link
to the work tree's own root is `-ef` that root, and taking it as one named the listing by its last
component alone and answered it out of the root's own directory of that name, past the `120000` the
index records. The filesystem is the whole of the evidence in one
place only: a listing with no repository over it, which is how the validator is run against a scratch
directory, and a path inside a work tree that git records nothing at, under **or above** — an
ordinary untracked scratch directory, and the temporary files a caller builds the three listings in.

**The property is that the two ways in agree**: for one commit, the three tree listings and the
working tree's `findings/` give the same answer, and the fixture suite checks that as a
property over repositories and branch names rather than case by case. It costs one thing and gains
another, both deliberate. An **untracked** finding file inside a tracked `findings/` no
longer counts for the directory form — the ledger is what is committed, a merge gate decides about
commits and never about a work tree, and the answer for a finding an author has written and not yet
added is `git add`. And where git records a **directory** at the listing path and the checkout holds
a link or a file in its place, the directory form now **resolves** the name from the index instead of
refusing: that is a loosening, and it is the point, because the trees resolve it too.

There is no `fix/` prefix. A bug worth a branch is worth a finding, so a repair names the finding it
closes, and a bug that is not filed yet is filed by the same pull request that repairs it — which is
what reading the whole range is for, since the repair deletes the file again in the same range.
`findings/` is not a substitute: it carries no repair.

An unrecognised prefix fails rather than defaulting, which is the point of the check: until it
existed, every prefix outside two `codex/` shapes fell into the audit's catch-all and was silently
given the most expensive review and the loosest fix set. `test`, `chore`, `perf`, `security` and
`build` are valid title types with no branch prefix; needing one is a gap to raise here, not a name
to work around. **Every head branch is in the vocabulary.** There is no exemption and no list: the
rule shipped with a migration list of the pull requests that predated it, that list was only ever
shortened, and it reached zero open pull requests — so a name outside the vocabulary is refused
whoever opened the pull request and whatever its number.

**The lane a prefix is audited in is one table, `scripts/lane.sh`, which in-repo readers source.**
(External box drivers such as `review-three.sh` deliberately mirror `lenses_for` statically rather
than sourcing `scripts/lane.sh` from an untrusted pull-request checkout, and fail closed to
`frontier` + `regression` on unknown prefixes or lookup failure.)
It was three copies — the audit's, the review poller's and the fix-brief writer's — each reading
`codex/findings-p3-*`, `codex/findings-*` and a catch-all, and none of those prefixes is in the
vocabulary above, so every branch fell into the catch-all and was given the most expensive review
and the loosest fix set with nothing said. Thirteen prefixes, eleven lanes, eleven `lane:*` labels:

| prefix | lane | review lenses | review effort | must fix before ready |
|---|---|---|---|---|
| `feature/` | `feature` | `frontier` + `regression` | max | P0–P1 (+ `security-trust` P2, P3) |
| `refactor/` | `refactor` | `frontier` | max | P0–P1 (+ `security-trust` P2, P3) |
| `ci/` | `ci` | `frontier` | max | P0–P1 (+ `security-trust` P2, P3) |
| `gate/` | `gate` | `frontier` | max | P0–P1 (+ `security-trust` P2, P3) |
| `standards/` | `standards` | `frontier` | high | P0–P2 (+ `security-trust` P3) |
| `docs/` | `docs` | `frontier` | low | P0–P1 (+ `security-trust` P2, P3) |
| `findings/` | `findings` | `frontier` | low | P0–P1 (+ `security-trust` P2, P3) |
| `fix-P0/`, `fix-P1/` | `fix-p0p1` | `frontier` | max | P0–P1 (+ `security-trust` P2, P3) |
| `fix-P2/` | `fix-p2` | `frontier` | high | P0–P2 (+ `security-trust` P3) |
| `bulk-fix-P2/` | `bulk-fix-p2` | `frontier` | high | P0–P2 (+ `security-trust` P3) |
| `fix-P3/`, `bulk-fix-P3/` | `fix-p3` | `frontier` | `docs-contract` low, every other category high | P0–P2 (+ `security-trust` P3) |

`fix-P0/` and `fix-P1/` share a row and so share a lane, as `fix-P3/` and `bulk-fix-P3/` do. The
`fix-p3` row is the one whose effort is a function of the **name** rather than of the lane: the
category is the one the name **begins with** — before the `_` in a `fix-P3/<category>_<desc>` name,
and at the front of a `bulk-fix-P3/` slug, so `bulk-fix-P3/docs-contract-sweep` is a `docs-contract`
batch. It ends at a word boundary, so `docs-contractual-review` begins with `docs` and not with a
category. A P3 name that carries none is reviewed at high, like any other code fix. `lane_for` puts
no branch without a P3 prefix in this lane. Should `effort_for` still be asked for this lane with
one, it answers low where the part after the first slash (the whole name, if it has none) begins
with the `docs-contract` category. With any other such branch, or with no branch, it answers max.
Fail expensive, never cheap.
The review of a `findings/` branch asks one question: whether any finding it files
duplicates one already filed. There is one exception: a `findings/` pull request that records a
red, where each pass also checks every fact the record gives against the logs and the source
(`findings/PROCESS.md` §10). **A branch outside the vocabulary has no lane**: `lane_for` refuses it
and prints the table, and the pull request carrying it is reported `branch-prefix-unknown` rather
than given a default.

**The P3 rule** (owner, 2026-12-22): in every lane an open `security-trust` P3 blocks as
`open-security-P3:<id>`, and any other P3 is dropped, with the two exceptions step 5 names. It
replaces the 2026-09-08 tolerance of three unwitnessed P3s.

Readiness to enqueue is that table, audited by `scripts/pr-ready-audit.sh`, which decides a pull
request's lane from its branch prefix alone, counts only the owner's review comments, keeps the
`lane:*` and `ready-to-merge` labels current (a label is its output, never its input, and
`ready-to-merge` is advisory: it reports the audit's verdict on the head it read, while the act
bound to that head is the enqueue itself, which names the commit), and with `--enqueue` adds
each ready pull request to the queue in the order its arguments give, so the caller states the
priority. **Limit on lens coverage:** `scripts/pr-ready-audit.sh` inspects only the newest
matching review comment and does not call `lenses_for` or verify multi-lens coverage (tracked in
open finding `AUDIT-JUDGES-ONE-REVIEW-OF-SEVERAL-LENSES`); on `feature/` (which requires
`frontier` + `regression`) or any multi-lens run, whoever enqueues must confirm every required lens
reported cleanly before calling `--enqueue`. For findings present in the newest review comment, a
`security-trust` P2 or P3 (or row-escalated `P0`/`P1`/`P2` `security-trust`) blocks regardless of
disposition (`open-P0:<id>` / `open-P1:<id>`, `open-security-P3:<id>`, or `open-security-P2:<id>` in
`P0–P1` lanes and `open-P2:<id>` in `P0–P2` lanes); for findings omitted from the newest review
comment, the full-ledger scan blocks every unfixed (`disposition != fixed`) `security-trust` row
while skipping `fixed` rows (it does not verify that a `fixed` row from an uninspected second lens
received a fresh pass — part of `AUDIT-JUDGES-ONE-REVIEW-OF-SEVERAL-LENSES`). Any other P2 a lane
need not fix is filed, one file per finding under `findings/`, with a `deferred` or `accepted-risk`
ledger row, when both the review JSON and the ledger row agree on one of the seven
non-`security-trust` categories (an uncategorised review P2 recorded `deferred` or `accepted-risk`
stays `MANUAL`). A witnessed P2 and a `MUST` deviation are fixed, as step 5 says.

**Trust boundary.** There is one trusted same-repository writer: the owner. A pull request can
edit `ci.yml`, `pr-policy.yml` and the validators they run and still turn both contexts green, so
the checks catch honest mistakes and are not the security boundary. The boundary is that only the
owner merges — or an agent the owner has delegated to, under the standing delegation of 2026-09-12
or a delegation the owner wrote for that pull request — after an independent review recorded per
step 4, and that the diff the owner reads includes any change to the gates.

**The second half of that is what the standing delegation had to be built around.** A delegation
written for one pull request was the occasion of the owner's read; a standing one removes the
occasion, and green checks cannot stand in for it — the opening sentences above say why: a pull
request can edit the checks that judge it, which is what makes this clause and not them the
boundary. So the standing form stops where a diff can reach the checks themselves. It reaches a pull
request only where **nothing in the diff can change what a required check runs, or how it judges
what it ran, and nothing in the diff amends that rule**; anything else is the owner's to merge, or
carries a delegation the owner wrote for that pull request — not one written for a class of pull
requests, which cannot have been the occasion of a read of a diff that did not yet exist. Either way
the owner has read the diff that moved the boundary. Until 2 January 2027 at 24:00Z the dated
exception at the end of step 7 puts two other readers in the owner's place, for stricter checks and
needed entries only.

**The second clause is there because this boundary is prose and nothing but the owner guards it.** A
pull request that rewrites the delegation rule touches no gate and changes no pass criterion, so the
first clause clears it; the rewritten rule then licenses the gate change, and the boundary has been
moved by a pull request the boundary itself let through. An amendment to step 7's rule, to this
paragraph, or to the review and triage a merge requires is therefore the owner's act on the same
terms as a gate change is. No check enforces that either — no required check reads this rule.

**That test is a property and not a path set, because a path set was tried and does not close.** Two
reviews broke two successive lists. `scripts/` was the first: the audit gate sources
`scripts/pr-ready-audit.sh` and, through it, `scripts/lane.sh`, and runs
`scripts/pr-review-parse.py`, so a change confined to `scripts/` turns a required context green on a
defect exactly as a change to the gate file does. `.cargo/` and the CI-contract tests under `src/effects/` were the second, and neither sits in any
directory the earlier lists named; `.config/nextest.toml` sits on the same side of that boundary. A
root `.cargo/config.toml` that binds a target `runner` has Cargo compile every test harness and
hand each one to a wrapper that exits zero, an unpinned `.config/nextest.toml` could add `retries`
or a `default-filter` under `[profile.ci]`, and the test that refuses `.cargo/config.toml` and pins
`.config/nextest.toml` whole is itself in the tree and editable by the same pull request. `ci.yml`'s Windows test step
additionally requires a single `cargo-nextest` `Summary` line meeting the per-shard passing-test
floor rather than trusting exit code alone. **What the property turns on
is what a file governs, not what kind of file it is**: the test that refuses a `.cargo/config.toml`
decides what every other pull request may add, where a test asserting that `src/util/terminal.rs`
makes control characters visible decides nothing outside that module — so the first is an instrument
and the second, like the fix it ships beside, is part of the subject. Step 7 carries the rule, both
its limbs, its worked examples and its cost. What the change does move is the classification —
whether a diff can reach a check is the delegate's call first, no check enforces it, and the merge
commit's own diff is the record after the fact. The delegate also merges on the owner's credential
rather than on one of its own, so the trusted same-repository writer is still the owner and still
one.

No automated process merges or mints a merge-gating check: there is no machine review check, no
App, and no token that can attest. A delegate pressing merge is not that process — it is the
owner's act performed by an agent the owner named, disclosed in the body, resting on the same
independent review; what this sentence forbids is a machine minting a gating check that stands in
for that review. A return of automated attestation needs a signer distinct from the owner's token,
structurally validated verdicts, and a reviewer that holds no attesting credential.

Keep workflow approval for **all** external contributors, and keep release immutability enabled;
bootstrap and audit both through the API:

```bash
gh api --method PUT \
  repos/sourcemaps/upstroke/actions/permissions/fork-pr-contributor-approval \
  -H 'X-GitHub-Api-Version: 2026-03-10' \
  -f approval_policy=all_external_contributors

gh api --method PUT repos/sourcemaps/upstroke/immutable-releases \
  -H 'X-GitHub-Api-Version: 2026-03-10'

gh variable set UPSTROKE_IMMUTABLE_RELEASES_REQUIRED \
  --repo sourcemaps/upstroke --body true

gh api repos/sourcemaps/upstroke/actions/permissions/fork-pr-contributor-approval \
  -H 'X-GitHub-Api-Version: 2026-03-10'
gh api repos/sourcemaps/upstroke/immutable-releases \
  -H 'X-GitHub-Api-Version: 2026-03-10'
gh variable get UPSTROKE_IMMUTABLE_RELEASES_REQUIRED \
  --repo sourcemaps/upstroke
```

Outside contributions are not accepted at present ([`CONTRIBUTING.md`](CONTRIBUTING.md)): a pull
request from a fork is closed without review. The workflow-approval setting above stays as defence
in depth, not because fork pull requests are expected. If outside contributions reopen, a fork pull
request is provisional: its checks are candidate-controlled, so the whole diff including workflow
edits is reviewed before merge. Do not add another same-repository writer
without revisiting this section. Required approving reviews stay at zero because an author cannot
approve their own pull request; if a machine account ever opens pull requests,
`require_code_owner_review` with the owner as code owner restores an exact-head sign-off. Any future
emergency bypass is pull-request-only, limited to an Actions outage or a rule that blocks its own
repair, and never a direct push.

## Release contract

Release tags use `v*` and the tag ruleset makes them immutable. Repository release immutability is
a separate mandatory setting: tag protection fixes the commit, release immutability keeps published
binaries from being replaced under it. GitHub applies it only to future releases, so enable it and
read it back before creating another tag. The release job's token cannot read that setting, so
`UPSTROKE_IMMUTABLE_RELEASES_REQUIRED=true` records the owner's readback and makes an incomplete
bootstrap fail closed. Re-read the live setting before every release.

The release workflow (`.github/workflows/release.yml`) supports both tag releases and a
publish-disabled `workflow_dispatch` dry-run mode. On `workflow_dispatch`, it runs `verify`, the
four build-once `cargo-nextest` sharded release test matrices (Linux musl x86_64 4 shards, Linux
musl aarch64 4 shards, macOS 8 shards, and Windows 16 shards with the 107-test floor), the 5-target
`binaries` builds (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`,
`aarch64-apple-darwin`, `x86_64-apple-darwin`, and `x86_64-pc-windows-msvc` from
`.github/scripts/release-assets.sh`), and archive verification without touching GitHub Releases,
crates.io, npm, Homebrew, or winget. On a tag `push` to `refs/tags/v*`, `verify` also requires that
the tagged commit is reachable from `origin/master` and that the tag matches `Cargo.toml` before
those test matrices and builds run. The publishing jobs (`github-release`, `crates-io`, `npm`,
`homebrew`, and `winget-manifests`) are strictly gated on `push` to `refs/tags/v*` and never fire on
`workflow_dispatch` dry runs. `github-release` refuses an existing mutable or incomplete release,
discards only an unpublished same-tag draft created by `github-actions[bot]` after a failed attempt,
and skips rather than overwrites a complete immutable release. Uploads must contain all five
expected digested assets, and no others; the workflow verifies GitHub's signed release attestation
and each downloaded archive (and each local archive on first publication) against its attested
digest. The GitHub release is created before the irreversible crates.io publish; `crates-io`
additionally refuses pre-release versions (`-`) unless `UPSTROKE_CRATES_ALLOW_PRERELEASE=true` and
runs `cargo publish --locked`. Create releases from an already merged mainline commit. Complete a
green publish-disabled `workflow_dispatch` dry run on the target commit before creating a new `v*`
tag.

**Before the first release that writes schema-4 logs, two obligations must be met.** They predate
the 2026-12-20 retirement (*Tech debt sweeps*), which left them in force. Their full records are at
`c1931863`, and `findings/README.md` gives the lookup:

- `PR454-POSITIONAL-AMENDMENT`: one check in `parse_log` (`src/topology/fold/parse.rs`) that
  refuses any committed line the writer would not write, with a table test over the canonical
  corpus. Every line the writer writes stays readable. The change keeps an explicit `"mounts": []`
  reading as empty, or changes that reading on purpose.
- `PR454-BULK-EDIT-QUEUE-SCAN`: a fix of its own, which lets the candidate queue
  (`src/topology/queue.rs`) answer for a task without a scan.

The same snapshot records a separate PR12 obligation in `PR11-OVERSHOOT-BOUND-IN-NO-OUTPUT`.
Before a budget-stopped run at width above one reaches a user, the report or status line must
explain the possible overspend. It includes the remaining spend of pipelines admitted before
the stop, including later review passes and re-asks. That amount is unknown at the stop and
cannot be bounded by counting invocations. A report change requires a schema version and
validator update. Keep the guidance to use `max_parallel = 1` for a narrow stop in the user
documentation. See `design/26_design_merge_queue_protocol.md` for the ledger requirement.

The 2026-09-01 relicensing requires each archive to carry `LICENSE`, `NOTICE`, and generated
third-party attributions. The automated archive-attribution gate is now enforced in `release.yml`:
`.github/scripts/generate-third-party-notices.py` generates per-target `THIRD-PARTY-NOTICES.txt`,
LF `LICENSE` and `NOTICE` are staged from `git show HEAD:*`, and
`.github/scripts/verify-release-archive.sh` inspects every archive in `binaries` and in
`github-release` both before creating the immutable GitHub release and after
`gh release verify-asset`.

`.github/workflows/nightly.yml` packages the newest `master` commit whose push run of `ci.yml` passed
as workflow artifacts, kept five days, and publishes nothing. It repeats the build, attribution and
packaging steps of `binaries`, so change the two together.

The `npm` job runs in parallel after `github-release` (alongside `crates-io`, `homebrew`, and
`winget-manifests`) only on stable (non-prerelease) `v*` tag pushes when
`UPSTROKE_NPM_PUBLISH == 'true'`. It runs on Node 24 (`npm >= 11.5.1`) using npm OIDC Trusted
Publishing inside the protected `npm` environment with
`permissions: { attestations: read, contents: read, id-token: write }` and **zero `NPM_TOKEN` and
zero repository or environment secrets**. It verifies the immutable release record and all five
attested release archives (`gh release verify`, `.github/scripts/validate-release-record.sh`,
`gh release verify-asset`, SHA-256 digest match against the release record, and
`.github/scripts/verify-release-archive.sh`), stages and packs all six packages via
`node npm/stage.mjs --pack`, publishes idempotently in `manifest.json` order (the five
`@upstroke/cli-*` platform packages first, unscoped `upstroke` last, checking `dist-tags.latest`
before publishing any unpublished package so a late run refuses to downgrade a newer live release,
and publishing with `--provenance --access public --ignore-scripts --tag latest` and an isolated
empty `--userconfig`), and verifies live registry readback (including `dist-tags.latest`) across
all six packages via `.github/scripts/validate-npm-record.sh`. Release `v0.1.0` predates the
five-target attribution contract and is not backfilled to npm.

Do not assume the `npm` environment is already protected: GitHub auto-creates an unprotected `npm`
environment on first workflow reference if it does not yet exist. Before enabling
`UPSTROKE_NPM_PUBLISH=true`, complete this mandatory 5-step bootstrap in order (mirroring the API
bootstrap and readback pattern for release immutability above, and re-reading the live protection
rules before releases):

1. Reserve all 6 npm package names (`@upstroke/cli-linux-x64`, `@upstroke/cli-linux-arm64`,
   `@upstroke/cli-darwin-arm64`, `@upstroke/cli-darwin-x64`, `@upstroke/cli-win32-x64`, `upstroke`)
   under the 2FA-protected `upstroke` npm org (with tokens disallowed on each package). **Do not
   configure npmjs.org Trusted Publishers yet** — opening npm OIDC trust before the `npm` GitHub
   deployment environment is created, protected, and read back allows an unreviewed branch or tag
   naming `environment: npm` to auto-create an unprotected environment and publish.

2. Create and protect the `npm` GitHub deployment environment (`v*` tag deployment policy + owner
   required reviewer) via the API:

   ```bash
   owner_id="$(gh api -H 'X-GitHub-Api-Version: 2026-03-10' user --jq '.id')"

   gh api --method PUT \
     repos/sourcemaps/upstroke/environments/npm \
     -H 'X-GitHub-Api-Version: 2026-03-10' \
     --input - <<JSON
   {
     "reviewers": [{"type": "User", "id": ${owner_id}}],
     "deployment_branch_policy": {
       "protected_branches": false,
       "custom_branch_policies": true
     }
   }
   JSON

   gh api --method POST \
     repos/sourcemaps/upstroke/environments/npm/deployment-branch-policies \
     -H 'X-GitHub-Api-Version: 2026-03-10' \
     -f name='v*' -f type='tag'
   ```

3. Read back and verify the live `npm` environment protection rules (owner in `protection_rules` as
   required reviewer, `custom_branch_policies: true`, `protected_branches: false`) and the `v*` tag
   deployment policy:

   ```bash
   gh api repos/sourcemaps/upstroke/environments/npm \
     -H 'X-GitHub-Api-Version: 2026-03-10'
   gh api repos/sourcemaps/upstroke/environments/npm/deployment-branch-policies \
     -H 'X-GitHub-Api-Version: 2026-03-10'
   ```

4. Only after step 3 readback confirms both protections are active, configure npmjs.org Trusted
   Publishers on all six packages (`sourcemaps/upstroke`, workflow `release.yml`, environment `npm`,
   zero `NPM_TOKEN` created).

5. Only after steps 1–4 verify clean, set repository variable `UPSTROKE_NPM_PUBLISH=true`:

   ```bash
   gh variable set UPSTROKE_NPM_PUBLISH --repo sourcemaps/upstroke --body true
   ```

The `homebrew` job runs in parallel after `github-release` (alongside `crates-io`, `npm`, and
`winget-manifests`) only on stable (non-prerelease) `v*` tag pushes when
`UPSTROKE_HOMEBREW_PUBLISH == 'true'`. It verifies the immutable release record and attested archive
digests for all four Unix archives (`aarch64-apple-darwin`, `x86_64-apple-darwin`,
`aarch64-unknown-linux-musl`, and `x86_64-unknown-linux-musl`), renders `Formula/upstroke.rb` via
`packaging/homebrew/render-formula.py` (including `bin.install "upstroke"` and
`doc.install "LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"`), and validates Ruby syntax via
`ruby -c`. The job keeps read-only `permissions: { attestations: read, contents: read }` (using the
read-only minted `github.token` for `gh release verify` and `gh release verify-asset`) alongside the
environment-scoped fine-grained PAT (`HOMEBREW_TAP_TOKEN`, restricted solely to
`sourcemaps/homebrew-tap`) inside the protected `homebrew` environment (which must be bootstrapped
and verified in the mandatory order below — never assumed to exist) to open an idempotent
`release/v<version>` PR (updating an existing open PR or no-oping when `Formula/upstroke.rb` is
already current).

Do not assume the `homebrew` environment is already protected: GitHub auto-creates an unprotected
`homebrew` environment on first workflow reference if it does not yet exist. Before enabling
`UPSTROKE_HOMEBREW_PUBLISH=true`, complete this mandatory 4-step bootstrap in order (mirroring the
API bootstrap and readback pattern for release immutability above, and re-reading the live
protection rules before releases):

1. Create and protect the `homebrew` deployment environment (`v*` tag deployment policy + owner
   required reviewer) through the API:

   ```bash
   owner_id="$(gh api -H 'X-GitHub-Api-Version: 2026-03-10' user --jq '.id')"

   gh api --method PUT \
     repos/sourcemaps/upstroke/environments/homebrew \
     -H 'X-GitHub-Api-Version: 2026-03-10' \
     --input - <<JSON
   {
     "reviewers": [{"type": "User", "id": ${owner_id}}],
     "deployment_branch_policy": {
       "protected_branches": false,
       "custom_branch_policies": true
     }
   }
   JSON

   gh api --method POST \
     repos/sourcemaps/upstroke/environments/homebrew/deployment-branch-policies \
     -H 'X-GitHub-Api-Version: 2026-03-10' \
     -f name='v*' -f type='tag'
   ```

2. Read back and verify the live environment protection rules (owner in `protection_rules` as
   required reviewer, `custom_branch_policies: true`, `protected_branches: false`) and the `v*` tag
   deployment policy:

   ```bash
   gh api repos/sourcemaps/upstroke/environments/homebrew \
     -H 'X-GitHub-Api-Version: 2026-03-10'
   gh api repos/sourcemaps/upstroke/environments/homebrew/deployment-branch-policies \
     -H 'X-GitHub-Api-Version: 2026-03-10'
   ```

3. Create a fine-grained PAT restricted solely to `sourcemaps/homebrew-tap` with
   `Contents: Read and write` and `Pull requests: Read and write` (no other repositories or write
   scopes), and store it as environment secret `HOMEBREW_TAP_TOKEN` in the verified protected
   `homebrew` environment:

   ```bash
   gh secret set HOMEBREW_TAP_TOKEN --repo sourcemaps/upstroke --env homebrew
   ```

4. Only after steps 1–3 verify clean, set repository variable `UPSTROKE_HOMEBREW_PUBLISH=true`:

   ```bash
   gh variable set UPSTROKE_HOMEBREW_PUBLISH --repo sourcemaps/upstroke --body true
   ```

The `winget-manifests` job runs in parallel after `github-release` only on stable (non-prerelease)
`v*` tag pushes when `UPSTROKE_WINGET_PUBLISH == 'true'`. As an explicit security boundary,
`winget-manifests` holds **zero repository or environment secrets** (no deployment environment,
never storing a classic `public_repo` PAT in GitHub Actions; using only the read-only minted
`github.token` with `permissions: { attestations: read, contents: read }` for `gh release verify`
and `gh release verify-asset`): it verifies the immutable release record and the attested
`upstroke-x86_64-pc-windows-msvc.zip` digest, renders and YAML-validates the three
`sourcemaps.upstroke` portable-zip manifests via `packaging/winget/render-manifests.py`, uploads the
`winget-manifests-v<version>` artifact, and prints ready-to-adapt local `winget validate` and
`microsoft/winget-pkgs` fork PR submission steps to `$GITHUB_STEP_SUMMARY`.

Release `v0.1.0` predates release immutability and is the sole legacy exception. Do not rerun,
replace or delete its assets. Its preserved GitHub asset digests are:

- `upstroke-aarch64-apple-darwin.tar.gz`: `sha256:552302e348273143665d2604130e6c1487647a90b496a8d8f789d30839175289`
- `upstroke-x86_64-pc-windows-msvc.zip`: `sha256:e88206643c07ac5cee418ed27ddbbb7e6bcffc1835e727a68bbd716f876c8871`
- `upstroke-x86_64-unknown-linux-gnu.tar.gz`: `sha256:94447cfd56d0d8ba5eae1ec391c2564a7ddba2fceb15cee35ce537a0ba00d798`

## High-blast-radius changes

Changes to event or replay schemas, Git/ref handling, agent permissions, `upstroke.toml`, the
design, CI, release, or rules deserve an especially narrow pull request and a focused fresh-context
review. A pull request can edit ordinary Actions workflows, so the independent review is the trust
boundary for changes to the gates themselves, and the owner reads those diffs line by line before
merging, or, where the dated exception at the end of step 7 applies, its two readers do.
