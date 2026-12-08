---
id: PR488-ZERO-POLL-NEVER-SPENDS-BUDGET
severity: P2
disposition: deferred
category: liveness
pr: 488
reviewed_sha: 2e9980feeb7b9fca0805a24c4fc11a56dccb76dd
location: src/interaction.rs:403
provenance: pre_existing
first_bad: dc564758ae90f179b93d915aa28d785d11eacb63
guard: "none in this diff: master's own; the lens's witness fails on master, the reviewed head and this head; deferred under the owner's 2026-11-27 exception for master's own reproduced findings (BRIEF.md:301); an unfiled note for the next findings pull request"
---

# A zero poll interval never spends the detached wait's budget

## Failure sequence

1. A library caller builds the detached answer source with `EventLogAnswers::with_poll`
   (`src/interaction.rs:365` at `2e9980fe`, #488's reviewed head; lines at that commit throughout
   this list), giving it a positive budget and a zero poll interval.
2. A question is raised and no answer file exists for it. `resolve` (`:389`) finds no answer
   (`:390`) and a budget that is not zero (`:393`), prints the question with its `upstroke answer`
   command (`:396`) and enters its wait loop, which runs while the budget is not zero (`:402`).
3. Each pass takes `let wait = self.poll.min(self.remaining.get());` (`:403`), which is zero, sleeps
   for it (`:404`), takes it from the budget (`:405-406`), which leaves the budget as it was, and
   reads the answer file again (`:407`).
4. The budget is not spent, so the line saying no answer arrived (`:411`) is not reached and the
   wait ends only if an answer file appears or reading it fails.

## What was run

The witness is the frontier lens's integration test
`positive_budget_expires_with_a_zero_poll_interval`,
`~/selfhost-fix-notifier-20261207/evidence/review-2e9980f/frontier/witness/PR488-ZERO-POLL-NEVER-SPENDS-BUDGET/files/tests/pr488_zero_poll.rs`
(SHA-256 `1527c637b5a37214b3cfd3f9cfbb2643fee48032a63dd3e58a8d9f97ca901a71`). It is kit evidence,
not repository code: there is no `tests` directory at `2e9980fe` or at `b87a43ac`. It resolves a
question with a one-nanosecond budget, first with a one-nanosecond interval, then with a zero
interval; its sleeper counts its calls and panics at the fifth (`assert!(calls <= 4, ...)`, line 12
of that file). The lens's command, as
`~/selfhost-fix-notifier-20261207/evidence/review-2e9980f/frontier/witness/PR488-ZERO-POLL-NEVER-SPENDS-BUDGET/command.txt`
records it, is `upstroke-build cargo test --offline --locked --test pr488_zero_poll`. The note
records that each run below used a scratch worktree and `~/selfhost-kit/cargo-iso.sh`
(`~/selfhost-kit/evidence-unfiled/pr488-zero-poll-never-spends-budget.md`).

| revision | result | record |
|---|---|---|
| `486a43f5`, master when #488 was reviewed | rc 101; panic at `tests/pr488_zero_poll.rs:12:9`, "poll 5, wait 0ns, budget 1ns" | `~/selfhost-fix-notifier-20261207/evidence/triage-r2b/master-f7.log` lines 28-29 (SHA-256 `77af2fb9737142dcaadffa26608d78085d0c329aabe1a8f0876485d6509eaecc`); `summary.txt` line 4 there |
| `2e9980fe`, #488's reviewed head | rc 101; the same panic and message | `~/selfhost-fix-notifier-20261207/evidence/triage-r2b/head-f7.log` lines 28-29 (SHA-256 `b042409cc6eef9fd8e99b7c44110ec236e7b05ceb5e1bafad34efb6598ce73d2`); `summary.txt` line 16 there |
| `e194874a`, #488's last head | rc 101; the same panic and message | `~/selfhost-fix-notifier-20261207/evidence/witness-turn-r3/after-f7.log` lines 28-29 (SHA-256 `0e534604431a80efca6b0a5bb2a33bd68c3136a7b16fffd5352f9720370e84fa`); `summary.txt` line 11 there |

`~/selfhost-fix-notifier-20261207/evidence/triage-r2b/SHA256SUMS` and
`~/selfhost-fix-notifier-20261207/evidence/witness-turn-r3/SHA256SUMS` list these logs, and
`sha256sum -c` passes in both directories (checked 2026-12-08). The first two runs were made from
17:30:29Z to 17:31:36Z on 2026-12-07, the third from 19:10:04Z to 19:11:12Z (each directory's
`summary.txt`).

## On master

At `b87a43ac`, `src/interaction.rs` is byte-identical to its text at `e194874a`, the last head
above, and `src/ir.rs` and `src/lib.rs`, the other files whose items the witness names, are the same
at both commits. The witness was not run at `b87a43ac`; that equality is the reason to read its
result as master's. The loop is at new lines: `with_poll` at `src/interaction.rs:385`, `resolve` at
`:409`, the budget check at `:413`, the question's print at `:416`, the loop at `:422`,
`let wait = self.poll.min(self.remaining.get());` at `:423`, and the line saying no answer arrived
at `:431`.

By `git grep` at `b87a43ac`, the calls outside test code that build an `EventLogAnswers` are
`EventLogAnswers::new` in `answers_for` (`src/interaction.rs:497`) and in
`src/engine/topology/entry.rs:1008` (with a zero budget). `new` passes `DEFAULT_POLL`, five seconds
(`src/interaction.rs:379`, `:382`). `with_poll` is public (`:385`) in a public module
(`src/lib.rs:17`), so a caller outside the crate can pass a zero interval; #488's ledger row says
the same in its words, "(the CLI polls every five seconds)"
(`~/selfhost-findings8-20261208/scratch/pr488-body.md:70`).

## History

The loop came with `dc564758` ("Step 8: event log, resume, status, ledger, and cross-process
answers"), the first_bad #488's ledger gives. At that commit the budget is a `Mutex<Duration>`
(`src/interaction.rs:314`), `with_poll` is at `:328`, and the loop takes
`let wait = self.poll.min(*remaining);` (`:365`). `git log -S 'self.poll.min'` at `2e9980fe` gives
`dc564758` alone. #488 changed the budget to a `Cell<Duration>` under
`PR488-DETACHED-WAIT-LOCKS-SINGLE-OWNER-BUDGET` (fixed in its ledger,
`~/selfhost-findings8-20261208/scratch/pr488-body.md:65`), and `git blame` at `2e9980fe` gives
`:403` to its commit `329e9997`; it kept the interval as master had it.

## Raised by

#488's second review pair, at `2e9980fe`: the frontier lens's P2 (the category is #488's ledger's),
in comment `7490169209` of 2026-12-07T17:20:14Z (saved in
`~/selfhost-fix-notifier-20261207/evidence/prelaunch-r231-20261207T225050Z/comments.json`, SHA-256
`c4b7fd8e3242c9a02072e4c841d722480b3940f5955fa681b0607dd3d37c3aeb`, as that directory's `SHA256SUMS`
lists it). The finding reads:

> The public `EventLogAnswers::with_poll` accepts a zero poll interval and a positive budget. With
> no answer file, every iteration sleeps for zero, subtracts zero, and reads the file again. A
> bounded test reached its fifth poll with a one-nanosecond budget on both revisions. The CLI uses a
> five-second interval. The failure affects library callers of the constructor whose budget logic
> this PR rewrites.

#488's ledger defers it with the guard above
(`~/selfhost-findings8-20261208/scratch/pr488-body.md:70`). Ruling r231 continuation 1 records it as
deferred, not fixed, because it is master's own and the owner's exception of 2026-11-27 covers it,
with no file under the findings directory on #488's head (exceptions (2) and (3),
`~/selfhost-rulings-20261113/r231-pr488-merge-decision/decision-c1.md:8`), and orders its note filed
in the next findings pull request (step 8 point 6, `:36`). #488 merged as `1bdb50ed`.

## What the change that takes this up should do

A change to `EventLogAnswers` that decides whether a zero poll interval is refused where it is set
(`with_poll`) or still spends the budget, so that a positive budget ends the wait. It takes
`positive_budget_expires_with_a_zero_poll_interval`
(`~/selfhost-fix-notifier-20261207/evidence/review-2e9980f/frontier/witness/PR488-ZERO-POLL-NEVER-SPENDS-BUDGET/files/tests/pr488_zero_poll.rs`)
as its regression test, and keeps the five-second interval `new` gives the CLI.
