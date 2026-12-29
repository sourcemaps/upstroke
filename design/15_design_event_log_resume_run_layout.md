## 15. Event log, resume, run layout (P6)

The durable run artifacts are **split in two**, by who is allowed to read each half. v0.2 adds a third, disposable execution root that contains code but no authority:

```
<repo>/.upstroke/runs/<run-id>/     # run-id = ULID — the ops surface
    events.jsonl                  # append-only source of truth
    plan.normalized.json          # the frozen plan this run executes
    artifacts/                    # conventions-brief.md, decisions-record.md, contracts
    questions/<question-id>.json  # rendered question payloads for notifiers
    answers/<question-id>.json    # answers dropped by `upstroke answer`
    run.lock                      # advisory; OS-released, so a crash leaves nothing stale
    report.json                   # projection of the log for humans; never read back
~/.upstroke/runs/<run-id>/          # agent-authored — outside every agent's reach
    transcripts/<task>-<attempt>.json
    reviews/<task>-<attempt>-review.json
    settings/<task>-<attempt>.json    # the per-attempt permission surface
    gates/<task>-<attempt>-<gate>.log
    gate-worktrees/                    # synced intents + disposable exact snapshots
~/.upstroke/workspaces/<repo-key>/<run-id>/  # v0.2; exact path recorded on run_started
    tasks/k<task>-g<generation>_<tag>/  # detached linked worktrees, one instance per incarnation
    merge/s<sequence>_<tag>/            # detached integration staging worktrees, likewise
    snapshots/<name>_<tag>/             # exact gate and review snapshots, likewise
~/.upstroke/                        # the machine directory: what is the operator's, not a repository's
    pools.toml                      # machine-level pools, written by `connect` (§17)
    upstroke.toml                   # machine-level settings, read beneath every repository's own (§17)
    capacity/usage/<pool>-<tag>.json    # the capacity tracker's stored provider reports (§13)
    capacity/serve/                 # the local capacity handler's private 0700 directory (§13, §18, §20)
        serve.lock                  # single-instance advisory lock (0600)
        serve.log                   # append-only durable decision log (0600)
        serve.sock                  # Unix domain socket listener (0600)
upstroke.toml                       # repo-root config, checked in
```

**The machine directory holds no run state.** `pools.toml`, the machine-level `upstroke.toml` and
`capacity/usage/` are configuration and a cache of what providers reported, and `capacity/serve/`
holds the local capacity handler's durable decision log (`serve.log`), single-instance lock
(`serve.lock`), and Unix socket (`serve.sock`) (§13, §18, §20); the machine directory still holds
no per-run event-log state — a run's state is its event log and nothing here. The capacity views
read `runs/<run-id>/owner.json` under it to find
every schema-4 run's public directory (§13), which makes the private halves an index as well as a
store, and changes nothing about who writes them. A usage report is one JSON file per pool,
written whole by the capacity tracker and by nothing else: staged beside its destination under a
name no other writer can pick and renamed into place, so a reader sees the old report or the new
and never part of either. The write is atomic and not durable, because a lost report costs one
refresh. Its name is the pool's name reduced to `[A-Za-z0-9._-]` and eight hex digits of the
name's SHA-256, and the file records the exact name, which the reader checks. The schema is
versioned and read strictly:

```json
{
  "schema": 1,
  "pool": "anthropic-api",
  "provider": "anthropic-cost",
  "fetched_at": "2026-11-23T12:03:00Z",
  "windows": [
    { "label": "month", "used_amount": 12.5, "resets_at": "2026-12-01T00:00:00Z" }
  ]
}
```

A file with an unknown field, a missing one, another `schema`, a negative or non-finite amount, a
timestamp that is not RFC 3339, more than sixteen windows, or more than 64 KiB is not a report:
the reader says so in a warning and the estimate falls back to what the other sources say, never
to a guess. This paragraph was added on 2026-11-23 with the tracker.

**An answer file is read, never taken.** Ingesting `answers/<question-id>.json`
reads it, and no reader of answers removes or rewrites it, so an ingestion
leaves the file exactly as it found it. Publication is create-once: each
publisher stages its answer in a file of its own and publishes it only where
no answer file exists, so wherever an answer file has been published a second
answer to the question is refused and never replaces the first. That does not
cover a legacy run whose log records a terminal answer with no answer file: a
crash before the question payload is rewritten leaves the payload open, and a
later `upstroke answer` publishes a second answer that is never ingested
(`src/engine/resume.rs`, `for record in &run.state.questions {`).
The answer file is part of the run-scoped run-directory
contents that the effects vocabulary's resource row R21 accounts for. This
paragraph was added on 2026-11-13 to record what the answer readers already
do, so that their tests have a design sentence to be held to.

A fresh sequential run reserves the global private root and its repository's
public root with exclusive directory creation before creating skeleton files,
opening the event log or entering early-error cleanup. An occupied root refuses
the new run and preserves the existing run's contents, including when two
repositories request the same run id. If public reservation fails, creation
removes only its newly reserved empty private root and reports a failed removal.
Skeleton creation failures retain partial directories for inspection. Resume
keeps its idempotent skeleton creation; schema-4 creation keeps its separate
marker and reciprocal-owner protocol.

**A run's private folder is the one in the user's home folder.**
By default, resume requires the recorded private root to match today's home
root as spelled or after resolving today's path. A library caller can supply
the root. A home refusal precedes the resume's worktree lease, run lock and
writes. Preparing an amendment can already have taken and released an
observation lock. Under the resume locks, the cutter must match the inspected
bytes and prove the committed first line before truncation. After sync, resume
compares the normalized bytes through the append handle and the public name
before replay. An identical substitute can pass. The name can change after the
final read. The later lines of a log are not proven. This paragraph was added
on 2026-12-23.

**A marker-less run directory is reclaimed only on a complete listing.** At
startup the census may reclaim a public run directory that has no marker only
when listing it completed and showed it bare or holding only the staged
`.creating.tmp`. An entry of that name that is not a regular file is contents,
and the directory is retained. A listing that fails retains the directory and
reports it unreadable, with the error, because a failed listing is no evidence
that nothing is there. Reclamation removes the directory by the shape that
listing showed, never by a fresh one, so a directory that gained contents since
is kept. Removal looks at the staged `.creating.tmp` again and removes only a
regular file, whatever wrote it; anything else of that name is contents and
keeps the directory. A change between that look and the removal is not seen.
This paragraph was added on 2026-11-14 to record what the census does.

New ULIDs retain the 48-bit timestamp and 80-bit suffix layout. The suffix is
the first ten SHA-256 bytes over `upstroke.ulid.v2` followed by a zero byte and
the big-endian timestamp, process id and nonce, with widths 64, 32 and 64 bits.
The separate fields remove the old XOR cancellation between a pid and nonce.
This changes newly generated values, not the spelling or interpretation of
persisted ids. It does not promise unpredictable or collision-free names;
exclusive allocation supplies the fresh-run ownership check.

Test scratch trees use a separate, test-only ownership token. Exclusive
directory creation is followed by retaining a directory handle. Checked use
and reclaim compare the current root's filesystem identity with that handle;
an observed replacement refuses and never becomes the token's claim through
disarm, failed reclaim or rearm. Once successful removal closes the handle, a
failed absence observation leaves a consumed claim that can report failure or
confirm later pathname absence, but cannot reopen a replacement for deletion.
A recursive remover's child-level `NotFound` is not proof of root absence.
Pathname absence also does not prove that an original directory moved elsewhere
was deleted. These are checks at operation boundaries, with the mkdir-to-open
and subsequent check-to-use intervals stated explicitly. They do not provide
continuous isolation against an active same-user writer or protect every child
path from such a writer.

The split keeps transcripts and reviewer records out of ordinary workspace reads, but the shipped host runner does **not** make the public half authoritative against hostile candidate code. Adapter deny rules reduce direct agent-tool access; they are defence in depth, not an OS boundary. Repository-controlled gates execute candidate build/test code as the Upstroke user and can discover the source worktree and modify `.upstroke`. A host-run event log is therefore an operational recovery record for trusted repositories and plans, not a tamper-resistant attestation. Moving coordinator authority outside every role mount and enforcing that with the external/container runner is a blocking backlog item before any stronger claim; use a dedicated OS account or VM for untrusted input.

The v0.2 execution root is deliberately non-authoritative. A container receives only its role's one worktree mount; it never receives the public log, sibling worktrees, or private artifacts. The single exception is a worker's or reviewer's own permission-settings file: the one the engine materialized for that invocation, which its command records and its arguments name. That one file is bound read-only; the directory holding it, and every other attempt's settings, are not. Beyond these, a container receives the operator's configured `[runner]` mounts, exactly as the run recorded them (`design/26` §6), and nothing that would reach the repository, its Git, the private root or a host credential location. On the host runner the agent permission surface remains the boundary and gate code is not OS-confined — the reason the container runner exists. Worktree disappearance is recoverable from events and internal refs, and cleanup follows a terminal event rather than creating one.

The `<repo-key>` is the first sixteen lowercase hexadecimal characters of the SHA-256 digest over
`upstroke-repo-key-v1`, one NUL byte, and the encoded path bytes (`OsStr::as_encoded_bytes`) of the
repository's canonical common Git directory, concatenated in that order. That directory is the path
`git rev-parse --path-format=absolute --git-common-dir` prints in the managed base, resolved by
`fs::canonicalize`. On Windows that resolution is a verbatim path, and its verbatim prefix comes off
before the bytes are taken: `\\?\C:\repos\upstroke\.git` is hashed as `C:\repos\upstroke\.git`,
`\\?\UNC\server\share\upstroke\.git` as `\\server\share\upstroke\.git`, and a path with any other
prefix as resolved. Elsewhere the resolved path is hashed unchanged.

The execution root is created only when the managed base is a real directory, the chain from the authorized private root down to the root carries no symlink or reparse point and no regular file, the canonical root is inside no repository worktree, and no foreign worktree is inside it. A run id is one plain path component, so the path recorded above is the only one it can name. Every create, reclaim and delete revalidates all of that before entering its effect funnel, and re-checks the chain inside the funnel, after its before-hook and immediately before the effect.

Current host-process crash containment is deliberately platform-specific. On Unix, ordinary descendants remain in an isolated process group and a separate cleanup reaper retains the run's cleanup lease if the conductor is killed, as does every `git update-ref` the engine spawns for as long as that child lives, so a resume cannot begin while a ref write of the dead run is still in flight; code that deliberately daemonises out of that group remains outside the host-runner contract. A container invocation is contained on Unix by the container runner's own cleanup reaper, armed before that runner's first container starts and holding no cleanup lease: if the conductor is killed it kills and removes every container the runner started, and it is cancelled only once each of them is established gone; Windows has no such reaper, and a killed conductor's containers are reclaimed by the next write command's startup census. On Windows, each command is created suspended, assigned to a private kill-on-close Job Object, and only then resumed. Direct-child success and timeout both terminate and boundedly observe that job empty; abrupt conductor death closes its non-inheritable handle and lets the kernel terminate ordinary descendants. PID scanning and `taskkill` are not part of the ownership protocol. Exact gate/review worktrees likewise record and sync a private intent before `git worktree add`; resume reclaims every such registration before it switches branches or dispatches another worker.

**A lock file is locked, never read.** `run.lock`, and `upstroke-worktree.lock` in the checkout's Git directory, exist to be locked. On Unix the hold is an `fcntl` record lock: it belongs to the process, a forked child does not inherit it, and the kernel releases it when the process ends. The kernel also releases it when the holding process closes any other descriptor it opened on that file to read or write, under whatever name the file was opened, so a process that holds one of these locks must not open that file again. The liveness probe answers without opening the file only when the run directory it is given resolves to the path of a claim its own process holds at that moment, and nothing else checks. It misses a claim another of its threads makes after that look, and, given the new path, a claim made before the run directory or a directory above it was renamed; it then opens and closes the file, and a lock its process holds on that file by then is released (`PR464-LIVENESS-PROBE-CAN-DROP-CONCURRENT-RUN-LOCK`, `PR464-SELF-PROBE-CAN-DROP-RUN-LOCK`). A holder that reads its lock file, as a path it was handed or through a file linked to it, releases the lock; nothing reports it, and that lock no longer refuses another process. This is known and kept (`PR458-PREVIEW-DROPS-CALLER-RUN-LOCK`). A lock that survives such a close belongs to the open file, so a forked child inherits it and a run that has ended reads as live while that child still holds the inherited descriptor: the fault this lock was chosen to remove. On Windows the lock belongs to the handle and has neither behaviour.

**A registry another process is writing.** *In force for the topology's registry accesses, as
`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md` designs them (§8, over §7, §6 and §5) and its implementation section
records. It needs no packet change. The frozen legacy engine's three accesses take it too: the item below that
begins "The frozen legacy engine's three registry accesses" names them, and "A legacy attempt the worktree
registry refused" says what a refusal does to an attempt.*

**The defect.** Every checkout of a repository registers its linked worktrees in one shared store,
`<common git dir>/worktrees/`, and Git writes a registration one file at a time.
- Every enumeration of the store dies on an entry half written, or prints a record for it that no
  reader can use: `git worktree list`, the sibling scan inside `git worktree add`, the engine's own
  scans.
- `git worktree prune` decides to delete an entry it finds before the entry's `locked` file exists, and
  deletes it later without looking again, even after the add has locked it and gone on. `git gc` runs
  that prune, and so does Git's automatic maintenance after a commit, a fetch or a merge in any
  checkout: through gc when gc is due, and on Git 2.55 whenever an entry looks prunable.
- The worktree lock excludes a second engine only from the same checkout, so two runs in two linked
  checkouts of one repository raced in the store
  (`PR11-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`). In an attempt the lost race ended the
  command resumably. In a merge verification it was foreign Git state: it spent one of the candidate's
  deferrals, or parked the candidate at `max_defers`.

**Every registry access is attempted again.** Every registry access the workspace manager makes is
one attempt: a list together with the parse of its output and, where the manager compares the
worktrees it lists, the resolution of each path the list names; an add; or one of the manager's
scans.
- A failed attempt is attempted again, after a short backoff, until the access's deadline. Nothing
  reads the store, Git's message or a file's timestamps to decide why it failed.
- A listed path that cannot be read fails its attempt, as a list Git could not finish does. On
  Windows a checkout that another removal has deleted while some handle on it is still open answers
  "access denied" to every open until the last such handle closes, and nothing in the error tells it
  from a path the filesystem denies. A path the resolution reads and refuses, such as a link with
  nothing behind it, is refused at once.
- An add first makes its destination as an empty directory. Git takes a destination over only after
  its own registry steps, and on any later failure removes it with its junk. So a failed add whose
  destination is still an empty directory the access can remove holds nothing to lose, and is attempted
  again.
- Otherwise Git may have taken the destination over, and nothing outside Git can tell a checkout that
  cannot be made from a prune that deleted the add's own registration: the end states are the same.
  The access refuses at once, resumably, as a registry refusal, and never returns that failure as Git
  state. So a verification whose snapshot cannot be made, for a path, a filter or a missing object,
  stops resumably and spends no deferral, and the run stops at it again until the cause is repaired.
- After a successful prevalidation — the add's gate, whose list of the registry is an access of its
  own — a destination that cannot be made, or that is not an empty directory when the add's access
  begins, is the add's own failure. It is returned as Git state at once, before `git worktree add`
  runs, so the registry's state cannot reach that answer. A store the gate's list fails on refuses as
  the registry's first, whatever is at the destination.
- What outlasts the deadline, ten seconds, refuses resumably, as a registry refusal, never as Git
  state a verification could defer or park a candidate on: contention, a registration a dead writer
  left torn, and any other fault of the store, such as a store nothing can write, a registration
  Git cannot list, or a listed path that stays unreadable. A failure the access cannot decide, such
  as a destination holding something the add did not leave, refuses at once.
- The deadline is nominal. The access admits no attempt after the first that begins at or after
  it, asks for no wait longer than the time left before it, and asks for none once it has passed.
  So the final attempt is the first that begins at or after the deadline: after a backoff the
  deadline cut short or, if the deadline passed while an attempt or the short decision after it
  ran, next, with no backoff before it. A store a writer leaves whole by the deadline is passed.
  Nothing here bounds the scheduling, the bookkeeping between an attempt and its check, a wait's
  wake-up, or the runtime of a Git command or of the short decision after it, which a filter, a
  large checkout or a slow filesystem can extend.
- On the topology coordinator a wait answers the coordinator's messages instead of sleeping. A wait
  that answers one that ends the command, such as a shutdown, ends the access there, with no further
  attempt, and the transition it waited in: nothing further is appended, published or spawned for
  it, and the run is resumable (the follow-up B record's §9.16).

**Within one process.** The registry lock no longer serialises registry access: retrying makes each
access safe against another's half-done work, whichever process or thread does it. The lock is held
shared by adds and alone by the repair that removes torn registrations, which must not read an add of
the same process in flight as a dead add's residue.

**No engine prune.** The manager's removals delete their own registration directly, and the store
itself when that leaves it empty. They never run `git worktree prune`, which deletes another
process's add in flight. A removal that finds no store at all removes an empty directory at its slot:
what a coordinator killed after making an add's destination leaves.

**A store that is a link.** Where `<common git dir>/worktrees` is a link, or another reparse point, to
a real directory when the run's manager is derived, that directory is pinned then, by its canonical
path, as the common directory itself is. The pin is filesystem-based and unconditional: it reads no
`GIT_COMMON_DIR`, and the directory may be any real directory. A link into another repository's
store is the layout R-C-REGISTRY's part 2 adopts. A removal that bound a registration there first
checks that the store is still that link resolving to that directory. It refuses, before anything is
deleted, when the link is gone, is a plain directory or anything else that is not a link, or resolves
elsewhere, and never falls back to walking from the common directory. Otherwise it walks and deletes
only its own registration below the directory, through plain components, and removes neither the
link nor the directory. A link at the store made after derivation is not pinned, and refuses the
removal as any link on its chain does. The pin is a path, not the identity of the directory: a plain
directory exchanged in at the same path, and an exchange between the check and the syscall, are not
seen. Capture, the registry reads and their refusals are unchanged, and part 2's shared-ref residual
stays as adopted.

**What stays outside it.**
- A coordinator killed inside a Git write leaves that write's processes running on Unix. That they
  can no longer reach the slot its resume uses is the slot instances' doing, below, not this
  access's (`PR329-A-RESUME-REBINDS-A-SLOT-ITS-DEAD-COORDINATORS-GIT-CHILD-STILL-WRITES`).
- An agent's own Git on the host runner and the user's Git in any checkout are attempted past as
  writers, and their own commands are theirs.
- A prune that no engine process starts deletes an add's registration in one of two ways. Such a prune
  is a host agent's, the user's or an IDE's, Git's automatic maintenance after a commit, a fetch or a
  merge in any checkout, Git's scheduled maintenance, or a prune already running.
  - So that the add fails, after Git took its destination over: the access refuses that, resumably.
  - Without failing the add: once Git has written the checkout, the add returns Ok whether the
    deletion lands before it returns or after, and no access can see that. The checkout is left with
    no registration, or part of one, and its Git commands fail or misread it: with its index deleted,
    Git reads an empty index and answers without failing.

  The engine meets the second by reading the checkout's registration, from files alone, wherever a
  checkout's Git state can reach an outcome. The registration is whole when the checkout's `.git`
  names an entry of this repository's own store that holds `gitdir`, `commondir`, `HEAD` and `index`,
  the first three non-empty, with the guarded process's Git taking the repository as its common
  directory, and `gitdir` back to the checkout. For a process started with no `GIT_COMMON_DIR` that
  the code composing its environment reports (§8's `composed_common_dir`), that is `commondir`
  resolving to the repository. For one started with a reported value, `commondir` names the
  repository whose store holds the entry, and the value, resolved from the checkout, names the
  repository. That second form is how a run whose `worktrees` store is a link into another
  repository, under an inherited `GIT_COMMON_DIR` naming the run's common directory (R-C-REGISTRY's
  part 2), stays whole: Git records `commondir` there as the other repository. A value the
  coordinator holds is not evidence for a process it starts, so a runner that reports nothing is
  read by the first form. A review pass that hands its runner no request — its permission file, its
  command or its budget fails before the first, or the first is refused admission — has started no
  process there: the only Git that has run in its snapshot is the engine's own, which made it, and
  the pass is read by the form for what the engine's own builder reports, as the engine's own reads
  are. Having no request is not a runner's report of nothing, and a pass whose request was admitted
  is read by what its runner reported.
  - A Git error from a manager command in a slot; an answer the engine reads from a checkout's index
    (the classification of a failed proposal pick, the capture's reads of conflicts and of the
    resolution manifest, the promotion's changed paths, a materialization's observation, a
    review-input read); a gate's or a review's verdict, and a gate's run that fails without one, its
    launch included; and an attempt's failure assessed in its own slot, met while the registration is
    not whole, end the command as a registry refusal, resumably. A gate's run that was cancelled, or
    whose process may still be running, is handled as before whatever the registration: neither is
    judged or settles an outage.
    The capture reads the registration before it writes its tree. Nothing is judged, published,
    deferred, parked or rejected for them, and no attempt or deferral is spent; the next resume
    settles or reclaims what the command left and runs the work again. Review passes a refused
    verification had charged are treated as `design/26`'s "The unavailable terminal's spend" says,
    and so is what a refused attempt had been charged, its worker's price and its review passes
    (`attempt_charged`).
  - A task worktree that holds anything while its registration is not whole is kept for the operator
    where a resume's recovery would have removed it, and where a live retry or reuse finds it not
    registered, missing or not holding its retained tree: the command or the resume refuses resumably,
    naming it, for as long as each check finds it so; the operator takes what it holds and removes the
    directory. A live retry or reuse whose verification fails in any other way, administrative residue
    among them, removes it as before, whatever its registration. Git cannot register again a checkout
    whose whole entry is gone; one whose registration is made whole again is treated as any whole one,
    and recovery's reclaim removes it with what it holds. Run-end closure, a halt's closure and
    terminal finalization remove it as they remove every other worktree.
  - A removal in a repository whose registration store is gone removes a checkout whose `.git` names
    an entry of that store, with whatever it holds, so finalization converges.
  - What a read after the fact cannot see stays: a removed `index` or `HEAD` that Git wrote again
    before the read — another process's index write in the engine's staging checkout, or the
    capture's own `write-tree` after its read, among them — a file the read does not check (a split
    index's shared file, a checkout's own configuration, a sparse checkout's file), and a file a
    checkout came to depend on later. Windows and macOS are reasoned, not executed.

  Configuration reduces the automatic starters and excludes none. Git's automatic maintenance after a
  command is off where `maintenance.auto=false`, `gc.auto=0` and, on Git 2.50.1 and later,
  `maintenance.worktree-prune.auto=0` are the effective values for the command that starts it; a
  checkout's `config.worktree`, or a process's `-c` or `GIT_CONFIG_*`, overrides them. Scheduled
  maintenance reads no `*.auto` setting: `maintenance.<task>.enabled=false` drops the task from runs that
  name no task, where effective, and a repository not registered for maintenance has none. An explicit
  `git worktree prune`, an explicit `git maintenance run --task=<task>`, which runs the named task
  whatever its `enabled` value, and a prune already running are stopped by no setting. The engine writes
  none of these settings: the user's configuration is not the engine's.

  These are the consequences of `PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION` that
  the owner's ruling of 2026-10-15 accepts: such a prune may end a command resumably or leave a kept
  worktree for the operator, and the run's claims for it are safety, not liveness.
- A writer that died mid-write leaves an entry that stays torn, and the access that meets it refuses
  resumably. Its own run's resume repairs it when Git can still list the store. When Git's listing
  dies on that entry, the resume refuses before any repair. The operator then removes that
  registration directory and the checkout it names, once no Git process is writing it, and resumes.
- The frozen legacy engine's three registry accesses take this access: `switch_branch`'s
  `git switch`, `add_gate_worktree`'s `git worktree add`, which holds the registry lock shared, and
  `cleanup_gate_workspace`'s `git worktree remove` with the `git worktree list` that decides whether
  it took the registration. Each is attempted again until the access's deadline and refuses there
  as a registry refusal (`UpstrokeError::RegistryRefused`), never as Git state; a failed add
  refuses so at once unless its destination is an empty directory it can remove. An attempt of the
  legacy coordinator that meets such a refusal keeps its output in a kept pin instead of
  discarding it.

**A dead coordinator's Git writers and the slot its resume uses.** *In force for the topology's
slots, as `48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md` designs them (§4, completed in §5) and its
implementation section records. The packet names the untagged paths; that record's erratum
E-FUC-3, which amends them for U's instances, is adopted as composed, under the owner's delegation
of 2026-10-11 (that record's §6.16).*

**The defect.** A coordinator killed inside a Git write leaves that write's processes running:
the add's checkout child, a filter and anything it starts. They name the slot by path or by
registration name. A resume that recreated the slot at the same path, under the same name, met
them there: a late `reset --hard` reverted a worker's paid edits, a failed add's junk removal
deleted the recreated registration and checkout, a late `HEAD` write moved its ref
(`PR329-A-RESUME-REBINDS-A-SLOT-ITS-DEAD-COORDINATORS-GIT-CHILD-STILL-WRITES`).

**One instance per coordinator incarnation.** A slot is a logical name; what the workspace manager
creates on disk is an instance of it, named for the incarnation that created it.
- An instance is the slot's component followed by `_` and a tag: `tasks/k<key>-g<gen>_<tag>`,
  `merge/s<seq>_<tag>`, `snapshots/<name>_<tag>`; its intent is
  `intents/<namespace>.<component>_<tag>.intent`, and its registration is Git's, named from the
  path. The tag is twelve Crockford base32 characters: the first 60 bits of SHA-256 over a fixed
  domain string and the incarnation's id, so every manager of one incarnation renders one instance.
- The incarnation id hashes, besides the clock, the pid and a per-process counter, 128 bits the
  process draws from the host. Two incarnations, in any PID namespace or on any machine sharing a
  checkout, share a tag only with negligible probability; the guarantee is probabilistic, not
  absolute.
- An incarnation adds, verifies and runs commands in its own instance only. Every other
  incarnation's instance of a slot, and a name written before instances existed, is residue: it is
  never verified as reusable, never reused, and every reclaim of its slot removes it — except an
  instance that holds anything while its worktree registration is not whole, which a resume keeps
  for the operator, refusing resumably (the external-prune paragraph above). So a fresh
  process's resume reclaims every earlier incarnation's instance of each open generation, its intent
  included, before it recreates the generation's worktree as its own instance, and a dead writer
  that acts afterwards acts on its own incarnation's paths.

**Every walk reaches every instance.** The manager's list of slots, which every reclaim walks,
reports each slot once, from three sources: every intent, tagged or not; every directory under a
slot namespace that is not the current incarnation's; and every registration whose `gitdir` names
one, read without Git's enumeration. A dead incarnation's add that had not yet run when its slot was
reclaimed recreates its checkout and registration but not its intent, and is reached there. The
current incarnation's own instances count only through their intent, so a torn registration of its
own that no intent names stays the refusal it was. A slot's removal removes every instance of it in
one execution of its effect site, each bound to its own registration; an instance that cannot be
removed refuses the command resumably, as any removal does, and nothing retains it. One case is
kept rather than removed: recovery's reclaim and recreation, and a live retry or reuse that finds
the instance not registered, missing or not holding its retained tree, first read every instance
of the slot, and refuse resumably, removing nothing, while one holds anything and its worktree
registration is not whole. The repair of a
registration a killed add left torn, which runs when Git's listing dies on it, removes that one
instance: the tear says nothing of the slot's other instances, a live one among them.

**Terminal finalization sweeps last.** Before it removes the execution root, the root's removal
sweeps every earlier incarnation's instance, by directory and by registration, through the removal
of its kind. An instance an earlier incarnation's still-running writer creates after that sweep's
scan keeps the root, or recreates it, and is the operator's to remove; the run's next finalization
or resume reclaims what it then finds.

**Engine Git children.** Every Git child the workspace manager starts runs with automatic
maintenance off and attached (`maintenance.auto=false`, `gc.auto=0`, `gc.autoDetach=false`,
`maintenance.autoDetach=false`), with rerere off (`rerere.enabled=false`), with
`worktree.useRelativePaths=false`, with `core.fsync=committed,reference`, with
`core.unsetEnvVars=PERL5LIB`, and with `GIT_NO_LAZY_FETCH=1`, `GIT_ALLOW_PROTOCOL` empty,
`GIT_TERMINAL_PROMPT=0` and `GIT_TEST_FSYNC=1`. So an engine command never starts maintenance that
could prune a registration from a detached process; an engine cherry-pick neither applies a
resolution recorded at some other time nor records one, and rerere state is no longer an input to
it; an engine add never changes the repository's format; and a command that needs an object a
partial clone lacks fails, naming it, until the operator fetches it. Git is told to sync the objects
and refs an engine command writes before it returns, and so before any event the engine appends
after it. Git hands these settings to the Git commands it starts itself in `GIT_CONFIG_PARAMETERS`.
Git for Windows takes the variables that `core.unsetEnvVars` lists out of its environment before it
starts a program, and a user's list can name that one. So every Git command of the engine, the v0.1
path's too, sets that list to Git for Windows' own default. No Git command of the engine is given
`GIT_ASK_YESNO` or `GIT_STRACE_COMMANDS`, by which Git for Windows starts a program that the
environment names. Where Git would ask whether to try a deletion or a rename again, it takes "no",
and the command fails. Which Git runs (`PATH`, `GIT_EXEC_PATH`) stays the operator's choice. Every
Git command of the engine has `fetch.bundleURI` empty, because a Git that does not know
`GIT_NO_LAZY_FETCH` would read a user's address there. The commands of `src/workspace.rs`, the
capture's among them, have `GIT_ALLOW_PROTOCOL` empty too, but `GIT_NO_LAZY_FETCH` is taken from
them: with it, Git 2.54 and 2.55 report no filter when the content of an attributes file is missing.
Without it Git fails and names the object. A filter question Git cannot answer is a refusal, and in
a capture it parks the task. These commands start neither the program of `core.alternateRefsCommand`
nor one for signatures. How Git syncs (`core.fsyncMethod`) stays the user's setting (§19). The
commands that can reach a hook run without any. `core.hooksPath` points at an empty directory, which
keeps out the hooks of a hooks directory. Git 2.54 and later also take hooks from the configuration,
so the engine reads their names right before each such command, at the managed base too, and
switches each one off (`hook.<name>.enabled=false`), and with them the five events its commands can
reach (`hook.<event>.enabled=false`), which Git obeys from 2.55 on. On Git 2.54 only the names
count: a hook that is configured between the read and the command, or that only the configuration of
a worktree names while the engine is adding it, still runs. A hook whose name holds `=` cannot be
switched off by name, and the command fails before Git runs, on every version of Git.

**Repositories and configured programs in a slot.** The engine's own Git runs on the host under
either runner, over the files a role left behind and over merged candidates. A repository among
them is more than data, because Git started inside one obeys that repository's configuration, which
can name programs. An attribute is more than data too: it can select a filter or a merge driver the
user configured, and that program can be a script a task has changed.

So a schema 4 capture never lets Git enter a repository. Before any Git runs there, it checks from
files alone that the worktree's `.git` file, read byte for byte as Git reads it, still names this
run's registration, because Git obeys the configuration of whatever repository that file names.
Before it stages anything it asks, with commands that start Git in no repository and run no filter,
whether the slot's index records a repository (a submodule), whether one stands in the worktree
where Git does not ignore it, in a tracked file's place included, and whether a clean or smudge
filter that the configuration names, by any key, covers a path it could read while it stages. Every
tracked path that still stands counts, changed or not, a link among them. If so, it stages nothing.
A path a repair declares deleted is not such a path, because the engine only removes it, and neither
is the worker's manifest. Nor is a path whose filter the configuration does not name: Git has no
program for it and stages the file as it stands, and the review-input read refuses the tree if it
still names the filter. A deleted attributes file answers from the index until the staging has taken
it out, so a deleted rule whose filter is configured still parks the task, unless a repair declares
the file deleted and the rule covers only untracked files. If the manifest is refused, nothing is
staged, and a path under a filter is the answer before that refusal. The engine removes a declared
deletion's file only when every folder on its way is a real one, never through a link. A repair's
declared resolutions change the index, and so does a manifest that displaces a directory. Either can
uncover any of these, so after each of the two the capture asks again, and on a hit it stages
nothing more. The engine stages the resolutions in two steps. It first takes out of the index the
paths declared deleted and those declared resolved where nothing stands. Then it asks everything
again, and only then stages the others, which can make Git walk a folder. If a deletion is declared,
an untracked file is asked about only after the first step, because a deleted ignore or attributes
file can have decided about it, and nothing before reads it. A refusal then comes with those
deletions applied. A tracked file is asked about before them, whatever they change for it, because
each writes the index, and Git can then read a tracked file again. On Windows the question about a
repository goes through a junction or a link to a folder, because Git goes through a junction, so
the tracked paths behind a true directory link are asked about too, also for a filter; only a link
whose target starts with a name, `.` or `..`, where the index records a link, is taken as it stands.
In a tracked file's place, any entry named `.git` counts as a repository. It also refuses a worktree
in which it cannot look at a path the index records, because a folder is closed to it, the absolute
path is too long for the system, or the look fails in another way. On Linux and macOS a name of more
than 255 bytes that the system refuses as too long is no such path: nothing can stand there. Git's
listing of the untracked files shows a repository that Git does not ignore. A failure of that
listing is itself a refusal: Upstroke cannot decide whether a repository stands there, stages
nothing further, and asks the operator to check Git, memory and the disk before directing the next
worker. A repository
that Git ignores is neither recorded nor entered. A `.git` in a directory in which the index still
records a file is no repository to Git, and the capture completes. The review-input read looks for a
submodule in the captured tree and in the index before it runs `git status`.

On every command it runs in a slot, except `rev-parse`, `ls-files` and reads of the object store,
the workspace manager also switches off by name each filter and merge driver that the configuration
read in that slot names.
No question is asked inside one command that takes an attributes file out of the index, or between
two paths of the second step, so there these switches alone keep an uncovered filter from starting.
They alone also guard a path declared deleted that an earlier capture resolved, which Git can read
again while it removes it. A file under a filter is then stored as it stands, and the task parks
because the next question or the captured tree names the filter. A path under a merge driver
gets Git's three-way merge. Where a command of the engine compares contents, it starts no external
diff and no text conversion (`--no-ext-diff`, `--no-textconv`): either can be a script a task has
changed, and Git would answer by what that program says. A name that holds `=` cannot be switched
off, and the command fails before Git runs. `git worktree add` runs at the managed base and is not
covered: no run starts over a path under a filter, and no capture or verification accepts one, so
the commits it checks out have none. Git prints `unspecified` or `unset` for a path without a
filter, and the same word for a path under a filter of that name. So while the configuration names a
filter `unspecified` or `unset`, a path with that answer counts as one under a filter, at a run's
start, in a capture and in a verification. The configuration is that of the checkout the question is
asked in: a filter that only another worktree's configuration names is not seen. The engine's
cherry-picks use the `ort` strategy and are not signed, whatever the configuration says.

A container is given a copy of the index (§26) and is gone before the capture starts, so a worker
there cannot change the answers. On the host runner a process that outlives its worker can still
write between a question, or the read of the configured names, and the command after it; it already
runs as the user, and that runner is no boundary against it.

**On Windows** an add refuses at once, before any registry access, when the `$GIT_DIR` Git for
Windows would be handed is longer than its budget of 220 bytes in UTF-8, the length Git checks; a
run cannot move its private root, so such a run is finished by a binary whose names fit, or
abandoned.

**Two inherited layouts refuse a schema-4 run** (adopted by the owner on 2026-10-15). A schema-4
(topology) run, and its resume, refuses before it makes or reuses any slot when the coordinator's
inherited environment holds, for `GIT_OBJECT_DIRECTORY`, `GIT_SHALLOW_FILE`, `GIT_GRAFT_FILE`,
`GIT_CONFIG`, `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, a value that is not an absolute path by the
platform's rule, or a `GIT_ALTERNATE_OBJECT_DIRECTORIES` entry that is not, split and unquoted
exactly as Git splits and unquotes that list; a value the check cannot classify exactly is refused.
The refusal names the variable and says to export it as an absolute path. It starts no process.
Legacy runs, probes and the legacy worker are unchanged, and `GIT_COMMON_DIR` is not refused: a
relative one is given its meaning at the started checkout (§26).

A schema-4 run, and its resume, also refuses before it makes or reuses any slot when the run's
common directory holds a `worktrees` entry whose canonical path's parent is not the canonical common
directory, and the coordinator inherits no `GIT_COMMON_DIR`. That is the condition under which the
`../..` record Git writes for a new work tree names another directory. The refusal names the entry
and its target. It starts no process. Legacy runs are unchanged. Where the registry is a symbolic
link or junction into another repository and the coordinator inherits a `GIT_COMMON_DIR` naming the
run's common directory, this start check does not refuse the run: Git's ref backends take a work tree's shared refs
from that work tree's own record and never from the variable, so a branch or tag a role writes or
reads in a work tree the engine made is the linked repository's. No engine sequence writes a shared
ref there.

**What stays outside it.**
- The run's refs are shared by every incarnation of the run, by design. On Unix the cleanup lease
  orders an engine `update-ref`; on Windows a terminated one's ref write landing after its
  successor reclaimed the lock is a window accepted as decision D5(b), under the owner's delegation
  of 2026-10-11, and filed as
  `PR330-A-DEAD-COORDINATORS-WINDOWS-REF-WRITE-CAN-LAND-AFTER-ITS-RESUME-RECLAIMED-THE-LOCK` (the
  record's §6.16).
- A coordinator started with Git's repository variables in its environment does not hand the ones
  that select a work tree (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_IMPLICIT_WORK_TREE` and
  `GIT_INDEX_FILE`) to a Git child or a role in a work tree the engine made, so instance isolation
  holds whatever the coordinator inherited. On the host the repository-wide variables still reach
  them, because those work trees were made under them; a role in a container starts from its image's
  environment instead. §26 states the full rule.
- An instance a still-running earlier writer creates after terminal finalization's last sweep is
  not prevented, and no run reports it. The resource ledger's model, which only tests evaluate,
  classes it as resumably open in its slot's row only when it is given a listing of the instances
  that stood at that sweep. The sweep gives it none: a test's observer takes one at the sweep's
  first removal, and so has none when the sweep removes nothing. Without it the model counts no
  instance as late. It stays until a later finalization or resume reclaims it, or the operator
  removes it.
- A prune the engine did not start (a host agent's, the user's, an IDE's, or Git's own maintenance
  in another checkout) is outside it: the external-prune paragraph above. The legacy engine's own
  Git commands start none, because they run with automatic maintenance off.

**When a Unix helper does not start.** The cleanup reaper and the job-control guard are forked before any agent exists, and each acknowledges its own startup within a fixed budget. A launch that does not see that acknowledgement fails, ends the helper with one `SIGKILL` and a **bounded** wait — by number, or through the identity the next paragraph describes — and reports what those two calls answered, alongside how long it waited, that budget, the descriptor ceiling the helper was closing against, and how the wait ended: on the helper's own report of the setup step that refused and the error it left, on the acknowledgement pipe closing with no report, or on the budget elapsing with nothing on the pipe. A helper that cannot finish its setup writes that report on the acknowledgement pipe it already owns before it ends, and the wait ends the moment the helper ends on every supported platform. On macOS the wait is a `select`, because `poll` on the FIFO the channel is built from never reports the writer's close. The point of reporting these is one distinction: a helper that had **already ended itself** before the signal, whose report or exit status names which of its own setup steps refused, against one that was **still running** and had to be killed, which says it was still working when the budget ran out. Nothing else is claimed. **The wait after the signal is bounded, and a helper still there when it runs out is left behind.** The wait asks the kernel for what it can answer without blocking and asks again until the helper is collected or a second budget of its own elapses; a helper that has not become collectable by then is one the kernel is not ready to hand back — in uninterruptible I/O with the signal pending, say — so the launch reports that it was left for this process's exit to collect and returns, rather than waiting on it. It must return: these launches hold the barrier under which the signal monitor refuses to kill or stop any registered group, so a launch that never returns is every running agent outliving a `SIGTERM` for as long as the kernel takes. Of the waits that end a helper, one is **not** bounded, and deliberately: the end of a run's cleanup reaper that has **acknowledged** CLEANUP or CANCEL, whose exit is what releases the run's cleanup lease the caller is about to act on, so releasing that caller early would let it proceed against a lease still held. A reaper that did not acknowledge CLEANUP — its pipe ended with no answer, it refused, or the request could not be written — is ended with the bounded wait instead, because its caller acts on nothing: the supervisor answers that failure by arming fail-closed termination of this process and returning an error, and a reaper the wait leaves behind holds the lease until it exits, as a reaper does after any coordinator death. The parent asks the kernel nothing about the helper beyond those two calls and the pipe it was already reading, and in particular a pid is never treated as evidence of which process it names — a wait that answers *not collectable yet* is reported as that and never as the helper: while an embedding host may reap this process's children with a wildcard wait, no observation the parent can make establishes that, and the message says only what the pipe carried and what `kill` and `waitpid` returned.

**Which process the end of a helper names.** A pid is not evidence of the process holding it: an embedding host may reap this process's children from its own `SIGCHLD` handler with a wildcard wait, a helper collected there leaves its number free for the kernel to hand to another of that host's forks, and no observation the parent can make tells the two apart. By default the end of a helper is the `kill` and the `waitpid` on its number described above, and that is best effort against such a host: the signal and the wait may reach a process that is not the helper. Upstroke asks no obligation of an embedding host for it, and states this rather than leaving it implied. On Linux an embedder may instead turn the identity path on with `UPSTROKE_HELPER_IDENTITY=1`. With it on, each helper is created by `clone3` with `CLONE_PIDFD`, so the descriptor that names it arrives with the child and there is never a helper this process cannot name; it is signalled with `pidfd_send_signal(fd, SIGKILL, NULL, 0)` and collected through the same descriptor, with `waitid(P_PIDFD, fd, WEXITED | WNOHANG)` asked again until the helper is collected or the bounded wait's budget elapses — except at the one wait above that is not bounded, the end of a cleanup reaper that acknowledged CLEANUP or CANCEL, which is `waitid(P_PIDFD, fd, WEXITED)` and blocks until the reaper has ended. None of these can reach a process the descriptor does not name. Those three calls are the whole of the path: it probes nothing, remembers nothing from one launch to the next, and makes no other call and no call by number. **The trust boundary is the host's syscall policy, beside its platform.** Setting the variable is the embedder asserting that its host's kernel and policy permit those three calls with those arguments — `waitid` with both of those sets of options — and answer them as the kernel does. Upstroke makes none of them on a host where that assertion has not been made, because a policy may kill the caller of a system call rather than refuse it, a process killed for a call takes no fallback, and no answer this process could read beforehand would stay true once a filter is installed. When the assertion does not hold: a policy that kills on one of the calls kills this process, as it would for any other call it forbids; a `clone3` that answers an error — `ENOSYS` on a kernel before 5.3 or under a profile that hides the call, `EPERM`, or a resource error such as `EMFILE` — fails the launch with a message naming the call and the variable, and no helper exists; a signal that answers an error, `ESRCH` included, leaves the helper unsignalled and unwaited, and the message says so; a wait that answers an error, `ECHILD` included, leaves the helper uncollected, and the message says so. Nothing falls back to the number. The path needs Linux 5.4, for `waitid` on a descriptor; it costs one descriptor per helper, held for the helper's life; and a launch with no free descriptor fails where the default would have started the helper. On macOS and the other Unix targets the variable has no effect, and the end of a helper is by number.

**Synced intents.** Each intent file is one JSON object with exactly four string fields, in this
order: `kind`, `slot`, `run_id`, `incarnation`. `kind` is one of `task`, `staging` or `snapshot`.
`slot` is the identifier of the slot instance the intent records, `<namespace>/<component>_<tag>`,
the canonical spelling of an instance of a slot the engine validated (a record written before
instances existed spells `<namespace>/<component>`); it names the instance for whoever reads the
record, and the filesystem path is derived from the intent's file name and the execution root,
never from this field. A reader
accepts no other key, no alias for a key or a kind word, no default for a missing field, and no
record whose `kind` disagrees with the namespace of its `slot`; any of those is refused. No code
in the engine acts on a record's contents: reclaim trusts the intent's file name alone, and the
record is provenance for an operator and for any future reader, which this contract binds. The
implementation is `IntentRecord` in `src/workspace_manager/naming.rs`.

**What an exact snapshot is exact against.** A snapshot is exact against the objects the repository
holds, never against the objects `git replace` points at them. `refs/replace/A -> B`
makes Git read `B` wherever `A` is named while `rev-parse` still prints `A`, so a resolve-once check
cannot see it: measured on git 2.43, `commit-tree A -p P` records the raw tree `A`
and `worktree add --detach` materialises `A`, while a process inside that worktree reading
through Git sees `B` — `git show HEAD:f` returns the replacement and
`git status --porcelain` reports the untouched checkout modified. Two trees for one
snapshot is not a tree §4's "ground truth is the diff" could name, so upstroke removes the ambiguity
rather than detecting it. On the schema-4 path every Git child of the workspace manager — its own
commands and its read-only reads — runs with `GIT_NO_REPLACE_OBJECTS=1`. On Git 2.42 and later the
variable is final. On Git 2.41, the oldest version `README.md` supports, it is not final: a
`core.useReplaceRefs = true` in a system, global, repository or worktree configuration file, or in
command-line configuration a child inherits, turns replacements back on for a child that carries only
the variable (measured with Git on 2.40.0 and 2.41.0 at each of those places; 2.42.0 and 2.43.0
held); that half is filed as `PR326-MANAGER-GIT-CHILDREN-CARRY-THE-VARIABLE-ALONE`. **The roles
carry no process-wide setting since PR12 activated schema 4**, because the variable is process-wide:
a role that creates or is handed a repository of its own lost that repository's replacements too
(`PR326-SCHEMA4-ROLE-ENVIRONMENT-REFUSES-REPLACEMENTS-EVERYWHERE`). A host role reads the managed
repository's recorded graph through the run's conditional include, the mechanism the next paragraph
describes for the v0.1 conductor, with its conditions spelled from the workspace manager's own common
directory and with the residual spellings that paragraph names (root's Q1, an accepted risk). A
container role reads it through its projected Git view, whose own `config` sets
`core.useReplaceRefs = false`; the view is writable and higher-precedence configuration outranks a
repository's, so that is the policy of the view and not a tamper-proof boundary
(`src/runner/container/view.rs`; root's Q2, accepted only in its host-witnessed scope). A
repository a role creates, clones or is handed keeps Git's own semantics, with the two exceptions
the next paragraph names. A replacement graph is a ref outside the recorded inputs of a run, so
a verdict that depended on one would not be reproducible from the record; an operator who wants
the replaced history judged rewrites it, and the run judges what the repository then holds. The
variable is one constant, `NO_REPLACEMENT_OBJECTS` in `src/workspace_manager.rs`, named at each
boundary that sets it.

**Exact snapshots are §5's; the recorded graph is every run's.** The released v0.1 path has no exact
snapshot: its workspace and its ephemeral gate snapshots come from `src/workspace.rs`, frozen at
PR5. Every Git child of that module refuses replacements all the same, built by the one function
each of them starts from, which reads the same constant and also passes
`-c core.useReplaceRefs=false`: on Git 2.41 a configured `core.useReplaceRefs = true` outranks the
variable, and a command-line setting outranks every configuration file. The runner the v0.1
conductor installs keeps its gates, reviewers and implementers on the recorded graph of the
repository the run manages. For every role it appends two conditional includes to
`GIT_CONFIG_PARAMETERS`, after every entry the role inherits or its overlay sets —
`includeIf.gitdir:<common dir>.path` and `includeIf.gitdir:<common dir>/worktrees/*.path` — both
naming a file that holds `[core] useReplaceRefs = false`. Where `worktrees` is itself a link, Git
resolves it before it matches, so the second condition names a path Git never sees, and a role in
a linked work tree of such a repository reads the replaced graph
(`PR781-A-LINKED-REGISTRY-ESCAPES-THE-INCLUDES-OF-A-HOST-ROLE`, deferred). Each component of
those paths, `worktrees` included, is matched with case unless the directory holding it finds it
under the other case, and then with either case of each ASCII letter. In a component that holds a
byte outside ASCII, each run of such bytes, with the ASCII character before it unless that is a dot,
is written as `*[! -~]*`, any text that holds a byte outside printable ASCII,
and every other character as in an all-ASCII component: a filesystem may find such a name in a
spelling its bytes do not give, a letter in its other case or another Unicode normalization. A run
that is all ASCII once put in lower case and then in upper case, such as `ß`, `ẞ` or the Kelvin
sign, is written as `?*`, or as `[!.]*` where it starts the name or follows the dot that does,
because a filesystem may find it under ASCII letters alone. A repository whose path differs from
the managed one's only in names that fit the same pattern, `cafè` beside `café`, or any name that
does not start with a dot beside `ß`, is then read as recorded too
(`PR781-A-NEIGHBOUR-THAT-DIFFERS-IN-AN-ACCENTED-COMPONENT-LOSES-ITS-REPLACEMENTS`, deferred). Git
reads `GIT_CONFIG_PARAMETERS` after every configuration file and after the counted `GIT_CONFIG_*`
pairs, so in the managed repository's main worktree and in every linked one, the run's snapshots
included, that setting comes last wherever Git names the Git directory in a spelling those
conditions match. What they still miss, where the filesystem equates it, is another spelling of a
character they match as itself, such as the Kelvin sign for `k`, the long s for `s` or `ß` for
`ss`, a run whose only character outside ASCII stands for an ASCII one or for nothing, and a
character the filesystem ignores, such as a zero-width joiner, added where no wildcard takes it
up: a role that names the Git directory so reads the replaced graph, and a gate over an untouched
snapshot then fails
(`PR326-A-SPELLING-THE-FILESYSTEM-EQUATES-READS-REPLACEMENTS-IN-THE-MANAGED-REPOSITORY`, an accepted
risk: its record lists the four kinds and gives the reasons). A repository
a role creates for itself anywhere else matches neither condition and keeps its replacements. So
does a repository whose path differs from the managed one's only in the case of all-ASCII components
held by directories that keep case, unless such a directory also holds
an alias of the managed path's component named with each ASCII letter's case swapped: a junction or
a bind mount then makes that directory look as though it folds, and the conditions reach the other
repository too (`PR326-A-JUNCTION-MAKES-A-CASE-SENSITIVE-DIRECTORY-READ-AS-FOLDING`, deferred). Nothing
is written into any Git configuration: the file lives in the private root, at
`<private root>/git/recorded-objects.gitconfig`, every run and resume writes it before its first
role starts, and the runner refuses to start a role while it is missing or altered. Configuration is
not an enforcement boundary: a later `git -c core.useReplaceRefs=true` inside a role still wins, and a
role that clears its environment loses the include. Git 2.40's `git merge-tree` reads a replaced
commit whatever its configuration says, so the floor is Git 2.41, and a run refuses an older Git by
name. Producer and consumer move together or not at all: a consumer of that workspace must read what
its own producer wrote or judge a tree nobody created, and a gate reading one graph over a snapshot
written from the other fails `git diff --exit-code HEAD` on a checkout nothing has
touched (measured on git 2.43: in both directions for a replaced tree or commit; for a replaced
blob, only over a snapshot written from the replaced graph). Until
`LEGACY-WORKSPACE-READS-REPLACEMENT-OBJECTS` closed, the frozen module read the replaced graph and
the v0.1 runner was exempted to match it; the change that closed it amended the freeze for this
isolation alone, and the exemption's reason went with it.

Every transition is an event `{ts, event, task?, attempt?, rung?, profile?, data}` — including `question_raised`, `question_answered`, `design_defect`, `capacity_snapshot`, `pool_exhausted`, `spend_down_engaged`, and, in schema 4, `attempt_charged` (§26). `status`, the ledger, and the capacity view are pure folds over this file.

**One fold, not two.** The engine never mutates run state directly: it appends an event and folds it back in through the same function `resume` and `status` use to rebuild state from the file, and it applies the event *as it will be read back* rather than as constructed. A live run and a replay of its own log are therefore the same computation, not two that agree by inspection. Two things deliberately do not survive replay — a session id and its `resume_next` flag, because both describe a conversation that believed it had left edits in a working tree that a crash has since rolled back (§14 pairs session-resume with tree retention precisely so the two never diverge).

`upstroke resume <run-id>` replays, verifies the run branch HEAD matches the last committed event (mismatch = refuse with an explanation), re-probes agents, re-snapshots capacity, and continues — parked questions intact. Git and the log cannot be updated atomically, so schema 3 makes the successful settlement itself carry the exact prepared identity: captured full run-branch ref, parent and tree feed hook-free `commit-tree`; the resulting commit, message, and deterministic private pin are verified before `attempt_finished` is appended. Publication compare-and-swaps the **recorded full branch ref**, never mutable symbolic `HEAD`, from the recorded parent to that commit, removes the pin with a non-dereferencing compare-and-swap, and then appends `task_committed`. Resume accepts only the resulting exact crash prefixes: parent plus matching pin means publish that object; commit plus matching pin means remove the pin; commit with the pin already gone means append the missing `task_committed`. A pin without a successful settlement is orphan residue and is removed without dereferencing symbolic refs. Any substituted or symbolic pin, third branch SHA, changed branch identity, or mismatched commit object refuses while preserving evidence. Schema-1/2 success has no prepared identity, so it is **never** adopted from parent plus subject alone; even a matching message can name an arbitrary tree. It also refuses when the frozen plan's digest moved, when the recorded chain structure no longer matches (a rung is an index into that chain), when the branch is gone, and when another process owns either the run or its physical worktree.

**Retired with the sequential engine (v0.2).** What this section says about a schema 1–3 run being
executed or resumed — its snapshots, kept pins and copies, its transition to schema 3, its settlements — describes the
builds that made those runs. This build writes no such run and never resumes one: `upstroke resume`
refuses it before a lock or a write. It reads the whole log first, so it can name another reason, such
as a log that can't be read or another private folder. `upstroke status` still reads the log. The
text stays as the record of what
those logs mean, and goes when the reader does. What other sections say about such a resume, the
advice in §17 to retry it included, is meant the same way.

**A legacy attempt the worktree registry refused.** *ADOPTED on 2026-10-11, with decision O8 (decision B) to
unfreeze the PR5-frozen legacy modules it changes and with ruling B-W924-R1-S, as an agent decision by
`pr11_decide_d` under the owner's delegation of 2026-10-11 (babysit's `0194a1e4…`) — follow-up D
(`48f2af7a:reviews/2026-10-02-pr11-follow-up-d-record.md` §1, as §2 to §4 amend it, and its Implementation section),
in force since pull request #331 merged on 2026-10-14. It calls the registry access of follow-up B (pull
request #329). At the legacy snapshots' add, removal and list, the whole scope of the owner's ruling B-W924-R1,
ruling B-W924-R1-S supersedes the retry it gave them with this paragraph's access. Its sentences on a pin that
cannot be written are follow-up D's repair of F1 of the owner's full review of #331, made on 2026-10-13 under the
owner's instruction "we fix F1 and record the rest", after that adoption.* A schema 1–3 run shares its repository's
worktree registry with every other checkout's runs. Its three Git children that
enumerate the registry — a gate or review snapshot's `git worktree add`, a snapshot's removal together with the
`git worktree list` that decides it, and the resume's `git switch` — each run as one attempt of that registry
access: a failed attempt is attempted again until the access's deadline, and what outlasts it refuses as a
registry refusal, never as Git state. After a failed snapshot add, an empty destination the engine can remove
holds nothing to lose, so it is made again and the add is attempted again; anything else at the destination refuses
as a registry refusal, so the add's own failure never comes back as Git state. When a snapshot's registry access
refuses after the worker's output was captured, the coordinator does not discard the checkout: it pins the
captured candidate — the branch, parent and tree captured before the refusal, never the index as it stands
then — as a commit at the attempt's prepared pin followed by `-kept`, whatever `HEAD` is by then, since nothing
publishes a kept pin, and its refusal names that pin. Every other attempt error after its worker ran, and a reviewed
candidate whose publication fails, keeps the checkout the same way: what the checkout holds, or the reviewed
candidate, is pinned at that name, and the error names the pin, or the pin's failure when it cannot be written. A path
that a clean or smudge filter attribute covers is one such failure when Git lists it for the checkout, since a capture
refuses such a path before `git add` could run the filter's configured code: the output then stays in the checkout
unpinned, the error says that nothing outside the checkout keeps it and what to fix first, and while the attribute
covers a path Git lists for the checkout — every path its index holds, a tracked one moved out of the checkout
included, and every untracked path not ignored — a resume that reaches that listing on the run's branch, with that
attempt the only one its log records in flight, refuses before discarding anything, saying the same; one that starts
off the run's branch stops earlier, before it switches to that branch, with the bare filter refusal, discarding
nothing either. The capture's refusal covers only the paths Git lists for the checkout: an ignored path in the way of
what `HEAD` holds, which the kept pin's capture adds with `git add -f`, is not checked (`FUD-F1R-IGNOREDFOOTPRINT`,
open).
Of the schema-3 pins, a kept pin is the one without a successful settlement that is not orphan residue. A resume
removes the checkout's copy of the attempt in flight only
once that attempt's kept pin holds it and a durable copy of the pin that the resume itself has written,
`kept-<task index>-<attempt>-<ULID>.bundle` in the run's public directory, holds it too: it captures the checkout
into a private index that changes nothing else of the repository, puts a missing pin back from a copy, writes the pin
when there is none or checks that it holds every changed path and everything in the discard's way, writes and syncs a
new copy, and reverts exactly those changes, writing nothing where anything stands; what it did not capture, a new
file the pin never held and a submodule stay, named. When it cannot, it refuses and removes nothing else. If a resume
that left guarded-recovery files in place then stops at a budget ceiling (before dispatch or after a rejected retry,
where the run-end report warns and names the remaining uncommitted paths instead of cleaning the tree), those files stay
in the checkout untouched. With no attempt in flight it discards as before, except when the replayed state holds a
budget stop with an unsettled interrupted attempt and uncommitted paths remain in the checkout: then it refuses before
touching the working tree, appending `run_resumed`, or dispatching a worker, naming the uncommitted paths and directing
the operator to move, revert, or remove them (not commit them on the run branch, because resume checks that `HEAD`
matches the recorded commit; pass an external file via `--config` to raise a config ceiling without editing tracked
files) before resuming again. When it reaches its lookup — a resume that refuses earlier, at its reclaim,
names none, and one whose later step fails returns that error without its warnings — it looks for a kept pin at every
attempt the run's log records, and names each one it finds, and the copy of the one it kept, with the `git fetch`
that restores the pin from it, with the
commands that take its output back as the repository records it — the index exactly, the working files through the
checkout's own conversions — deletions included: with replacement objects refused, as every legacy Git command
refuses them. It never removes a kept pin; the operator does, and a removed pin is named no more. Every legacy Git
command also runs with Git's automatic maintenance off, so none of them starts a `git maintenance` or
`git gc --auto` that could prune a registration another checkout is writing.

v0.2 extends that shipped exact-identity rule into two candidate/merge transactions. After fixing the verified tree, the engine creates and temporarily pins an immutable commit object; `candidate_prepared` is the sole successful settlement for that candidate-producing attempt and records exactly one complete attempt/base/commit/tree identity before the authoritative candidate ref moves, so resume adopts only that exact shape. Recovery then appends the missing `task_candidate_created`, whose append position establishes FIFO order. `merge_rejected` similarly embeds the complete frozen repair-task payload and admission state so rejection, task registration, key assignment, `AwaitingRepair`, and either runnable or human-gated repair state are one append rather than a rejection/spawn/question crash window. A human-gated admission's embedded question is itself authoritative for status, notification, and `upstroke answer`; it is not followed by a duplicate `question_raised`. Each `merge_verification_started` has exactly one terminal record: successful evidence lives inside `merge_prepared`, code failure inside `merge_rejected`, and infrastructure/crash outcomes inside unavailable/interrupted events. There is no standalone successful or failed finish event before the state-changing append. `merge_prepared` records disposition, expected integration SHA, proposed SHA, candidate, verification evidence, and repair lineage before `git update-ref` advances the run ref by compare-and-swap. On resume, expected-old means retry that same transition and append `task_merged`, proposed means append the missing `task_merged`, and any third SHA means refuse; `already_present` uses equal expected/proposed SHAs, so the same rule becomes a checked no-op. A proposed commit with no prepared/rejected terminal event is residue and is reverified; a dangling merge-review process is settled as interrupted with unknown spend first. The event schema moves rather than teaching `task_committed` a second meaning. The complete protocol and fault table are §26.

**Gates are taken from the record, not re-derived — and not refused over.** `run_started` records each effective gate in full (name, command, shell, timeout) and a resume rebuilds and runs *those*, exactly as it reads the review plan from the record rather than re-resolving who judges. This is the property a live run already has for free: config is parsed once at pre-flight and gates execute from memory, so a mid-run edit to `upstroke.toml` cannot change what a running task is verified against. Honouring the same snapshot across an interruption is what makes every `task_committed` in one log mean the same thing — and it matters concretely once runs self-host, because the workspace an implementer edits *contains the `upstroke.toml` its own gates come from*. Refusing on a mismatch was the first design and was worse in both directions: it left the weakened-gate case detected but the run dead, and it made a gate edit that the run's own reviewed task legitimately committed permanently unresumable. A config that differs today is a warning naming the difference, not an error; the edit simply applies to the next run. Logs predating the record re-derive and warn, saying whether the recorded gate *names* still match — which is proof rather than suspicion when they do not — and that resume writes what it settled on into its own `run_resumed`, so the next one is an ordinary record-bearing resume rather than a second re-derivation that could land somewhere else. `shell` is recorded because it is half of what a command means (`cmd = "true"` always passes under `sh` and is not a program at all under `cmd.exe`); the portability that argued against pinning it does not exist anyway, since `private_dir` already records an absolute host path. The finding and the withdrawn refusal remedy were recorded on 2026-08-11. An attempt the log ends mid-flight is settled as `attempt_interrupted`: recorded in the ledger with unknown spend (in schema 4, unknown beyond what an `attempt_charged` in the log records for it), but not counted against the rung's allowance, because nothing judged the code — the same rule §19 applies to an outage.

**Effort and worker bindings are taken from the same run snapshot.** `run_started.effort_policy` records the resolved implementation value at small, mid, and frontier plus the review value, while every chain records each rung's exact agent and model plus whether it was pinned. Every worker and every review pass reads those snapshots, so editing `[routing.effort]`, adding a pin, or installing another CLI between processes cannot change one run's execution identity or standard. A mismatch warns and continues with the record; a changed chain shape refuses because recorded rung indices would no longer mean the same thing. Start a new run to adopt current routing.

Those identity fields require event schema 2. A schema-1 log remains readable by a current binary: its first resume re-derives the missing policy and bindings once with explicit warnings, then records them on `run_resumed`. Before it appends any event whose meaning depends on the new identity, it appends `run_schema_upgraded { from: 1, to: 2 }`. Current replay validates that transition; an old binary does not know the marker and therefore refuses instead of silently continuing a run whose new fields it would ignore. Later resumes are record-bound and do not append a second marker.

The complete-review and atomic sequential-settlement contracts begin at event
schema 3. A schema-2 binary ignores the recorded per-pass timeout and retains
its 60 KiB prompt truncation; it would also ignore the ladder transition now
embedded in a failed `attempt_finished` and could spend the same known failure
again after a crash. Fresh runs therefore write schema 3, and a current binary
resuming a schema-1 or schema-2 run appends a transition to 3 before another
attempt. Older binaries refuse that opening schema or transition instead of
silently applying weaker verification or replay semantics. Every failed
sequential attempt embeds its retry, escalation, deferral, terminal failure, or
parking decision in the same durable settlement. A parking settlement carries
the authoritative question too; it is not followed by separate ladder,
`question_raised`, or `task_parked` events that a crash could strand between.
A declined `question_answered` likewise freezes the contemporaneous
`on_task_failure` decision, so resume can append a missing task settlement
without reinterpreting the human's already-durable answer through edited config.

Schema-3 success validation uses `AttemptRecord::is_successful`: no failure record and every
review pass approved. A non-passing review without a failure record is inconsistent and is
refused before replay. It cannot authorize a prepared commit or the following `task_committed`.
Normal review failures retain their recorded failure and ladder or parking decision. This
checks the existing settlement contract without adding fields or changing the schema number.

The v0.2 execution topology consequently begins at event schema 4 because its
task states and transactions change execution meaning. Fresh topology runs write
schema 4 in `run_started`; older binaries reject them before folding. Existing
schema-1 through schema-3 runs are refused fail-closed on `upstroke resume`
before locks or writes — there is no sequential resume and no 3 → 4 upgrade.
Starting a new run is the compatibility boundary for adopting worktrees,
candidates, and the merge queue.
