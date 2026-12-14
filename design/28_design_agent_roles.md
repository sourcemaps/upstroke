## 28. Agent roles within one run

**Proposed on 2026-12-14; not decided and not built.** This section proposes who decides what inside one run once more than one model role takes part in a task: the owner, the run, the worker, the task reviewer, and a bounded answering role that may answer a worker's factual question before the owner is asked. Nothing here binds until it is decided: §1 to §27 describe the product as they stand, and this section edits none of them. Every statement carries one of three labels. **Built** is what master does now, with the source that does it, checked at `f13681a4`. **Required** binds any build of this proposal, whatever mechanism meets it. **Candidate** is one mechanism that would meet a requirement and may be replaced; a spelling, a lock or a number marked as a proposal is to be verified, not settled. The cuts it would be built in, their recovery and their acceptance cases follow the worked question; none is scheduled, and no release is part of this proposal.

### Who may decide

**Required.** A person starts every run and accepts its plan (`upstroke run`, §18; the plan is frozen when execution begins, §5); no role does either. The owner is a person, and only the owner changes a required line, approves spend, changes a budget or a binding, continues or gives up a task, or decides a question of security or policy. Each role has one row, and each row can be tested with every other role replaced by a fixture.

| Role | Inputs | Decides | Must not | Evidence | Tested alone by |
|---|---|---|---|---|---|
| Owner, a person | each question as rendered (§18) with the lines it offers; `status`; the report | starts the run and accepts the plan; the owner-only acts above; an explicit overrule of an offered numbered line | write the log or a ref; overrule by free text | the published answer, with origin `owner` and its overrule field; the run's `question_answered` | `upstroke answer` against a fixture run: the file it publishes, each refusal, the exit code |
| Run, the coordinator (§14, §26) | the plan and settings `run_started` froze; published replies; each role's typed output | whether a reply is well formed, current and eligible, and who is asked; dispatch, ladder, budget and merge; replay | take an owner-only act; accept a reply that fails a check; read authority into a quote | the event log, the run's refs, status, the report, the export (§25) | its fold and replay over scripted logs and replies, with no model |
| Worker | the task's numbered lines; the plan-wide lines they link; the brief; every answer with its origin and any overrule; retry feedback | how to meet its lines; whether its question is factual or the owner's; to follow a tagged line over an ordinary answer, saying why | commit or move a ref (§4.1); change, waive or reread a required line; answer itself; treat a quote as authority | its diff (§4.3); its final message, with any question and any conflict it explains; its transcript | its prompt rendered from a fixed brief, and its outcome parsed, under a scripted adapter |
| Task reviewer | the task, its acceptance and binding lines; the diff; every answer with origin and overrule; the worker's conflict notes | its verdict (§11, step 2); to reject an answer's advice, requiring rework for it only where a binding line is violated | ask the answering role; settle policy, security or spend; require rework on advice alone | its verdict, naming the violated line | its prompt and its verdict's parse, from fixed inputs |
| Bounded answering role | the question; the task's lines; the plan text they link; the original brief; this task's earlier answers; eligible decisions already recorded | a factual answer citing an eligible source, or that it cannot answer | read the repository or run a tool; answer on authority, spend, budget, binding, security or policy; overrule; keep a session | its answer, origin `answering`, and its citation; the call's record and charge | the eligibility check over fixed inputs, and a scripted adapter's answers |

**Required.** The run checks each reply before it counts, and owns the records, the refs, dispatch and replay (§4.4; §26: "The coordinator alone writes the event log and Git refs"). A fresh role, the answering role or any later one like it, has no standing session and no independent pipeline: each call starts a session that ends with the call, and runs inside the pipeline of the task it serves, under no worktree, permit or lease of its own, charged to that task (§13). The ordinary checks are unchanged and no answer moves them: the diff (§4.3), gates and tests (§11, step 1), the budget (§19), the ladder (§11, step 4), the merge queue (§14, §26) and the permission surface (§20). A reviewer that rejects an answer's advice fails the attempt for it only through a violated binding line; every other ground for failing is §11's as it stands.

**Required.** Every answer carries its origin, `owner` or `answering` with the citation it gives, and the overrules that apply to the task. The worker's prompt and the reviewer's prompt both show them, and so does every reader: status, the report, the export and replay. They hold for every later attempt of the task, session-resumed or cold, for its applicable repair descendants and across a resumed run, however many failures follow: they are not retry feedback, and the window below never drops them.

### Where an answer goes today

**Built.** A worker asks by ending its final message with `UPSTROKE-QUESTION:` (`src/engine/attempt.rs:32`, prompted at `:589`, read at `:499`), and the run parks the task with the question inside its `attempt_finished` (`src/engine/topology/settle.rs:77`). Its answer comes back only through an answer source (`src/interaction.rs:317`): an attached terminal, a published file, or none. From there:

| Boundary | Source | What happens |
|---|---|---|
| Publication | `src/answer.rs:313` (`answer_open`), `:337` (`publish`); `src/interaction.rs:156` (`write_answer`) | `upstroke answer` checks the reply (`src/engine/topology/observe.rs:501`) and publishes `answers/<id>.json` create-once by hard link, with no lock (`src/interaction.rs:151`); a second answer is refused (§15, "An answer file is read, never taken"). |
| Poll | `src/engine/topology/run.rs:1576`, `:2031`, `:2047`; `src/interaction.rs:321`, `:405`; hard block `run.rs:562`, `interaction.rs:409` | the loop asks the answer source before every selection; a hard block prompts at an attached terminal or waits up to `wait_on_block_secs`, reading every 5 s (`interaction.rs:379`; §12). At an attached terminal the source is `TerminalAnswers` (`:342`), whose poll is the default that takes nothing (`:325`); under `interaction = "never"` it is `UnattendedAnswers` (`:491`), which takes no answer at all. |
| Settlement | `run.rs:2399` (`ingest_answer`), the append at `:2420` | the run appends `question_answered` with the key, the question, the answer, `via` and the words (`:2413`); `via` names the channel, never who answered. The question is then settled (`observe.rs:477`), and a later answer is refused as no longer open (`src/answer.rs:215`). |
| Later feedback | `run.rs:2427`, `Brief::record_answer` at `:1284`; `src/engine/attempt.rs:30`, `:581`, `:599`, `:603`; session resume `:519`, `:606`; review `run.rs:1310` | words that pick no option become a `human` feedback entry, shown as "an instruction from a person" (`attempt.rs:624`). A cold attempt's prompt shows the last six entries (`MAX_FEEDBACK_ENTRIES`) and a session resume only the last, so an answer followed by enough failures leaves the worker's prompt while the reviewer's `decisions` keep it. A chosen option or a spend approval adds no entry (`run.rs:1293`). |

### The answer surface

**Required.** An overrule is its own act and is never read out of free text: words that say "ignore T2" are an ordinary answer and overrule nothing.

- `upstroke answer` takes a dedicated flag holding the offered line's number beside `--text`, as `upstroke answer <id> --overrule <line> --text "…"`. It refuses a line the question did not offer, and one whose text has changed since the offer.
- The attached terminal takes a fixed word and the line's number, as `overrule <line>`, then the text, as it takes `skip` today (`src/interaction.rs:368`, `:447`).
- The record has a dedicated overrule field holding the line, the digest of the text offered and the scope; `question_answered` carries it and every reader shows it.

**Candidate.** The spellings `--overrule`, `overrule` and the field's name are proposals. So is a short publication lock, held only while one publisher stages and links its file and never across human input or a model call. So are the quote limits: an inline quote of at most three words and 16 characters once whitespace is collapsed, matched with exact case and punctuation, and inline evidence of at most 512 UTF-8 bytes.

### An ordinary pass adds nothing

**Required.** A task that passes on its first attempt, with no repeat and no question, makes the same calls in the same order, with the same charges, as master does on the same accepted input, schedule and review settings:

| Step | Master (Built) | With this proposal | Charge |
|---|---|---|---|
| 1 | dispatch: a worktree at the integration head, a lease and a permit (§14) | the same | none |
| 2 | the worker's attempt | the same; its prompt shows the numbered lines the plan holds | the worker |
| 3 | gates in order (§11, step 1) | the same | none |
| 4 | review passes in order (§11, steps 2 and 3) | the same | each pass |
| 5 | `candidate_prepared`, the queue, `merge_prepared`, `task_merged` (§26); a stale base re-runs every gate and pass | the same | each re-run pass |

The answering role is called only for a question, so here it adds zero calls. Two tasks whose leases are disjoint still run at once under a `max_parallel` above one, as on master: no fresh role holds a permit or a lease of its own, and the publication lock is held across no model call.

**Built.** With review off (`[routing] review = { enabled = false }`) the review plan is empty and no warning is given (`src/review.rs:295`, `:309`), unlike `cross_family = false`, which warns (`:377`). The log holds only that plan on `run_started`, and the report prints `gates: none` for gates (`src/engine/report.rs:914`) but nothing for review. **Required.** A run with review off says so at start, before its first dispatch; in the log, where status and every other reader find it; and in the report. The pass above then makes master's calls without step 4, as it does today, and answering adds none. With no reviewer, a conflict the worker explains is shown in the report as unreviewed. **Candidate.** One text for all three, recorded on `run_started` and `run_resumed`: `warning: review is off ([routing] review = { enabled = false }); no reviewer judges any task, and no explained conflict is checked`.

### A worked question

**Required**, shown on one example. The line tags, the numbering and the question's spelling are a **Candidate** until the plan grammar for them is decided. The plan holds plan-wide text and task `t-retry`:

```text
P1 [required] No client waits longer than 600 seconds.
P2 Malformed headers are ignored and the default backoff applies.
## Honour Retry-After  <!-- upstroke: id=t-retry -->
T1 [required] Parse Retry-After as delay-seconds or an HTTP date.
T2 [required] Clamp every wait to P1.
T3 Log the parsed delay at debug level.
```

1. **A factual question.** The worker ends with `UPSTROKE-QUESTION: fact; lines T1, P2: is a negative delay-seconds malformed?` The run finds it typed factual, naming lines the task holds, the task's first question (1 of 3), with an eligible adapter and no question of authority. So it makes one fresh answering call, charged to `t-retry`, holding the question, T1 to T3, P1, P2 and the original brief.
2. **Provenance.** The answer is "Malformed: ignore it (P2, "are ignored")". The run checks the quote against P2 as it holds it, records the answer with origin `answering` and its citation, and the next attempt's prompt and its review both show them.
3. **A conflict.** Had the answer said "wait as long as the server says", it would conflict with T2. The worker follows T2 and says why in its final message; the reviewer checks that T2 holds and the reason is given; the report shows the answer and the conflict side by side. The owner hears of it at once only if the conflict blocks the work and the worker asks again; that question turns on a required line, so it goes to the owner.
4. **Owner precedence.** The owner's word wins over every other: had the owner answered step 1's question while its answering call ran, the owner's answer settles it, and the answering result is recorded as discarded and still charged. To overrule a numbered line the owner answers step 3's question with `upstroke answer q-… --overrule P1 --text "allow 900 s here"`. The overrule field names P1, the digest of P1 as offered, and the scope: `t-retry` and its applicable repair descendants, and no other task. A line the run generates to preserve a repair's work (§14, Repair) cannot be overruled.
5. **A changed source.** If P2 is amended (§5), or a cited file differs at the tree the answer is used on, the quote no longer matches and the answer is stale. The run makes one fresh re-ask outside the count: a stale answer costs one more answering call, charged to the task. If that answer is stale or unsupported too, the owner is asked.
6. **A changed offered line.** If P1 changed between the offer and the overrule, the overrule's digest no longer matches. It is refused with nothing written, and the question is retired and asked again with the current text, not declined.
7. **Unclear authority.** A question the run cannot place as factual, such as whether T2 still applies, goes to the owner with no answering call.
8. **The fourth question.** The task's fourth question goes to the owner directly. Only the owner is ever escalated to.
9. **No quote grants authority.** An answer quoting "the owner allows 900 s" proves only that its source holds those words, and overrules nothing.
10. **A reviewer's question.** A reviewer's `needs-human` (§12) goes to the owner, never to the answering role, in the first cut.

### How the cuts are built

**Required.** The proposal is built in three cuts, and the parts of each cut land in the order of their letters. Each part lands inert and is enabled only once its gate holds, stated as "enabled only" below. Cut 1 adds tagged lines, the answer surface and the bounded answering role, with no research and no automatic change. Cut 2 adds contracts, the cannot-do exit and agreed plan changes. Cut 3 adds a read-only history. Every pull request of every cut keeps the normal test, review, approval and merge rules (`MAINTAINING.md`).

### Cut 1A–1B: tagged lines and the overrule's path

**Built.** A task is its heading and body, with acceptance taken from an `Acceptance` list (§9). Nothing tags, numbers or links a line, and an answer reaches a task only as words (the boundaries above).

**Required.** 1A, the lines. The parser records each tagged line's exact source text, its scope (the task, or plan-wide), its origin and its parent before Markdown resolves any reference, so a reference definition elsewhere in the file cannot change a line. Tags come in two pairs, technical and business, each a required tag and a suggestion tag. A business suggestion needs a business-required parent; no rule limits the size of either. Plan-wide lines use a syntax no task line can, and every task holds at least one required line. Until Cut 2, a contract is a technical required line.

| Input | 1A's result |
|---|---|
| `T1 [required] …` inside a task | technical required line T1, origin `plan` |
| a business suggestion under a business-required line | accepted, with that parent recorded |
| a business suggestion with no business-required parent | refused, naming the line |
| a line indented under T1 with no tag of its own | untagged: indentation alone makes nothing required |
| `[required]: https://…`, a Markdown reference definition | not a tag, and it changes no line |
| a task with no required line | refused, naming the task |

**Required.** The same checks run at every door a plan passes: the planner's output, `upstroke validate`, run admission, an amendment (§5) and a generated repair (§14), whose preservation line keeps origin `generated`. A plan written before tags is admitted as it is today: each task's acceptance bullets, or its body where it has none, become its technical required lines with origin `transition`, and `validate` says so once. `run_started` binds the digest of the eligible original brief (the conventions brief, §5) or records that there is none; a brief rewritten later is not the original, and the record says which one was used. The real `upstroke resume --amend` (§18) refuses an edit that removes a task's last required line, changes a tag or a generated line, or changes a line an open question offers, and appends nothing and dispatches nothing; its replay case runs that command on a fixture run and compares the log byte for byte. **Candidate.** The tags `[required]`, `[suggestion]`, `[business-required]` and `[business-suggestion]`, and the origin `transition`.

**Required.** 1B, the overrule's path. The overrule (the answer surface, above) travels through every hop: the `upstroke answer` flag and the mailbox file it publishes, the terminal's word, the fold, both prompts and the report. A question records the digest of exactly what was displayed, its text and each offered line as rendered, and an overrule binds that digest. An overrule of a line not displayed, or any action on a retired or settled question, is refused as stale with nothing written. When an offered line changes, the run retires the question and raises it again with the current text in one durable append; retiring is not declining, so it freezes no `on_task_failure` decision (§15) and fails nothing. Generated origins survive every step. Replaying the log twice gives the same overrules, scopes and retired-and-raised pairs. Enabled only once every door above refuses the table's refused rows.

### Cut 1C–1F: readers, publication, recovery and the answering call

**Required.** 1C lands the readers before anything writes the records they read: the fold, replay, accounting, status, the report, a new export `schema_version` (§25; it moves independently of the event schema) and the machine-level evidence (§13). Each shows every item with its reason: returned, rejected, discarded, escalated and skipped. Review-off runs (above) and empty diffs (§11, step 1) keep their current outcomes.

**Required.** 1D, publication. Before any paid path, the run proves that the run named is real and its private half (§15) is the caller's and names this checkout; that the question is open and complete, with every offered line; that the mailbox is create-once and collision-safe; and that its locks are taken in one safe order on every supported platform. Each of these is refused with nothing written: a copied checkout, whose private half names another; an id that matches more than one question exactly, by prefix or by case; ids that collide; a closed question; a claim an interrupted publisher left. The publication lock serializes both publishers, the CLI and the terminal, and callers within one process, and is never held across human input or a model call. A published answer wakes a terminal waiting for input as well as the poll (today `TerminalAnswers` takes nothing, `src/interaction.rs:325`). Under `interaction = "never"` eligible answering still runs: its answer is recorded when the call completes cleanly, and work it leaves unresolved parks as it does today. Only the run appends.

**Required.** 1E, settlement and recovery. An owner's answer settles its question as soon as it is durably acknowledged, without waiting on an answering call; the settlement links that call's invocation and only results already durable. An authenticated answering return that loses, earlier or late, is staged as its own outcome, `discarded`, naming the winning question and invocation. Known costs, actual returns and discards are each counted once. A losing return never changes the winning brief, authority or convergence. A cost no route reports is recorded as unknown, never as zero, and known spend is shown as a lower bound. Before a run seals, it reconciles every receipt and proves no writer is live. Each interruption below is replayed twice, with the same fold both times:

| Interrupted at, or order | Outcome |
|---|---|
| the answer file's sync, or its parent directory's | one answer published, or none and the question still open |
| staging a return, or the owner's acknowledgement | one settlement; a staged loser is `discarded` |
| the append, or the feedback written after it | the append whole or absent; the feedback rebuilt from the log |
| the owner acknowledged before the answering result is appended | the owner settles it; the return, earlier or late, is `discarded` and charged once |
| the answering result appended first | it settles; the owner's later publication is refused as no longer open (`src/answer.rs:215`) |
| a lost return: the call charged, its result never staged | its known cost counted once, its result unknown |
| a lost grant: capacity granted, no call started | the grant reconciled and closed, nothing charged |

**Required.** 1F, the answering call, enabled last. A question typed factual that the worker is unsure of, below the task's count (default three), gets one fresh call with tools disabled and isolated from the repository, on another model than the worker's where one is available, and with a recorded warning where the model is forced to match. No eligible adapter, or unclear authority, sends the question to the owner. Material is admitted only when positively eligible and bounded: the question, the task's lines, the plan text they link, the original brief 1A bound, this task's earlier answers and eligible decisions recorded before the run. A named source file is admitted only once an authorized read proves its regular blob and its tree identity, before any prompt is composed. Refused, with no repository scan and no further access: ignored, untracked, private or secret-bearing data, aliases, paths that escape the tree, inputs changed since they were named, and inputs that cannot be verified. A test plants a synthetic private sentinel and proves it never leaves the boundary.

**Required.** An initial answer whose quote its source does not hold goes to the owner. Exact quotes are checked again at the tree the answer is used on, a merge's combined tree included; a stale one earns one fresh re-ask outside the count, charged to the task, then the owner (step 5 above). The quote and inline-evidence limits are the Candidate numbers above, to be verified. Longer evidence becomes a bounded summary with a reference, and the full bounded evidence is staged durably in the private half before the reference is appended.

**Required.** Each distinct role and ordinal (the answering call, each re-ask, and in Cut 2 each researcher) is admitted durably before dispatch against the run, the task or change, the trigger, the profile, the entitlement and capacity (§13, §27). Answering, research and convergence are charged to the task. A parked worker releases its slot while a live grant is kept, and a fixture at `max_parallel = 1` shows the run still progresses. Use is enabled only once reconciliation is proved both with a capacity handler and without one (§13). There are no speculative retries and no invented prices: an unpriced route stays `?` (§17). Cut 1 has no research and no automatic change.

### Cut 2A–2B: contracts, the cannot-do exit and advice

**Built.** Artifact wiring (`needs`, `out`) records one producer per artifact and only warns (§9). A declined or unanswered `Unblock` fails the task and blocks its dependents (§19), and nothing locks a file a producer wrote.

**Required.** 2A, contracts. A contract is a technical declaration linked to the plan, with exactly one producer, references that resolve, consumers that may repeat, identities compared as the platform compares paths, and its files and tests locked when its producer merges. Only added work relevant to it, and that work's merge repair, may touch them, and no overrule reaches a contract. A gate failure feeds the next attempt; a ladder exhausted with no eligible frontier binding goes to the owner.

**Required.** The cannot-do exit names the required lines the worker cannot meet. Named suggestions are discarded with no call. Below the task's cap each named line is cleared on its own; if a required line survives, the owner sees every named line with its clearance. A decline fails the task and blocks its dependents; a contract still blocking after the owner's answer is raised again. Only a qualifying worker exit whose contracts survive starts a change process, one for that set (2C). Added work not yet merged stays eligible for amendment (§5).

**Required.** 2B, advice. An eligible unsure question may use one researcher between two fresh answering calls. A reviewer's ambiguity may be answered so; policy, security and spend stay the owner's. Before paying for a change, the run proves attainable two independent impact documents, one frontier proposal informed by the earlier attempts, and review of both documents and the proposal by another family, independent of their authors. Each is checked again against the head, plan revision and read set it used, a path touched and then reverted included; stale evidence is regenerated and reviewed again. A supporting quote proves only its source.

### Cut 2C: agreeing a change

**Required**, on one example. Task `t-config` produces contract C1, which `t-retry` and `t-client` consume. `t-retry` exits naming {C1} and `t-client` naming {C1, C2}; a repair of an older merge (§14) is queued, and `t-cache` has a publication already prepared (`merge_prepared`, §26).

1. Both exits are persisted before anything acts on them.
2. `t-cache`'s authorized publication settles, and the protected repair runs first.
3. The overlapping sets become one set, {C1, C2}, serialized whole. A conflict with work outside the change is queued with no start, hold or call, and reconsidered on the then-current head and plan. A self-dependency or a cycle goes to the owner at once.
4. The change's starts and the holds it owns are recorded before anything is paid.
5. At acquisition and at the atomic agreement the edit is checked again against added paths, widened leases and pending merges. A stale, conflicting or partial edit is refused whole: real spend and starts are kept, only the change's own holds are released, and the trigger stays unresolved and is verified again. No lease is bypassed and no repair is silently discarded.
6. The agreed edit keeps every existing required line, overrule and output. New tasks inherit only existing lines and links to changed contracts; a new requirement goes to the owner. Merged work is not rewritten and no task is dropped.
7. On agreement, affected passed candidates retire and restart cold on the current head, with the reason and no failed attempt charged. Replacements stay outside repair ancestry, so `max_merge_repairs` (§17) does not count them.
8. If a task T is replaced by A, then B, only both merging discharges T and enables its consumer.

**Required.** Each step is interrupted and replayed. Added work that fails, exits queued while a change runs, and disjoint work are each covered under both `on_task_failure` policies, `halt` and `continue` (§17). 2C lands inert and is enabled only with 2D and 2E in force, and only once no admission after a recovery can recreate a cycle.

### Cut 2D–2E: bounds and convergence

**Required.** 2D, bounds. A change process has at most three actual starts by default; added tasks are bounded in total, even when unpriced; agreed changes are counted once per changed contract. An optional limit on the part of the run budget that changes may spend, unset by default, adds a `[budgets]` key and a flag, and is enforced before every new covered call, reviewer, retry or attempt across all changes and added work. Work already in flight may overshoot it; independent work follows the ordinary failure policy and ceilings (§19). **Candidate.** `[budgets] change_usd` and `--change-budget`.

**Required.** 2E, convergence. Deterministic checks run first, and fresh advice is asked only for the cases they leave unresolved. The run tracks repeated questions, rejected answers, agreed changes and their evidence, excluding failed work. After two positive checks on a task, the next threshold is answered negative by rule, with no call. An optional spend trigger checks before the next spend, failed retries included. Nothing changes automatically on a negative result or after final success. Typed outputs and their consumers are validated. A spike's output is a required repository file. Until change handling is enabled, a spike that shapes the plan is resolved before the run starts; after that, an assumption a spike disproves becomes a contract exit.

### Cut 3: a read-only history

**Required.** A read-only list with one row per occurrence: run, task, source, disposition and reason. Runs R1 and R2 both hold task `t-retry`; R1's has two suggestions with the same text from distinct origins, and R2's has one. The list holds three rows, and the same three after any number of replays: equal text from distinct origins is never merged. A log written before the tags, or the part of one before a format transition, is shown as an explicit row saying its history is unsupported, naming the format, never as an absence. The list makes no call, edits no plan, creates no obligation, has no effect on a verdict, and neither ranks nor automates anything.

### Acceptance across the cuts

**Required.** Formats. Retiring a legacy format is a change of its own, separate from each Class C wire change. Before a retirement, the real old reader and its upgrade (§15: a current binary resuming a schema-1 or schema-2 run appends a transition to 3) are proved on real logs; after it, the binary refuses that format at line one, the `run_started` that names it, with nothing appended. Helpers the current formats share, and ownership witnesses that still apply, are kept. Before every incompatible change the released writers are checked again: a change takes a required header on schema 4 only while no release writes schema-4 logs, and once one has shipped it opens schema 5 (§5's rule for `plan_amended`); each later cut repeats the check. Operators finish their runs before upgrading (§15: no in-flight run appends a 3 → 4 upgrade), and historical spend and reset evidence that is still current (§13) stays readable. Compatibility starts with release 1.0. No release is part of this proposal.

**Required.** Families. Reversing which family the default review plan names first (§17: `claude-code/claude-opus-5`, with `codex/gpt-6-astra` as the alternative) is a separate decision outside this proposal. The priority fallback here is future work, and none of it is built. Tests prove each family reachable when two are served behind one CLI (§17's `copilot` pair), and prove refusal for a required worker (§17) and an explicit second opinion (§11, step 3). Only a proven family-capacity deny at priority may move an eligible default task review, plan review or top-asker answer to another family, and the move is recorded and replayed. Required independence is never relaxed, and neither an unreachable handler (§27: never a deny) nor a `work-open` deny moves anything. A second shared-pool denial takes the relevant reset or deferral (§19), then exhaustion. **Candidate.** The capacity classes `answer`, `research`, `convergence`, `plan/impact`, `plan/proposal` and `plan/review`, over §27's existing grant, wait and deny protocol. The engine launches no handler (§13: the operator starts it).

**Required.** Checkpoints. A downstream Test checkpoint is an ordinary Test task: it sees the tree read-only and is judged on its own checkpoint diff only. It passes only with proof that the configured gate discovered and ran its test (§11, step 1, test provenance). On its failure the default `on_task_failure = "halt"` still halts. A test that fails at the run base and passes at the head cannot by that alone attribute a piece of work: any future attribution rule needs attributable evidence from before and after each piece, and a counterexample showing a behaviour-preserving refactor is not attributed, before it is enabled.

**Required.** Each later change names, at its delivery head, the frozen registrations it adds or moves: event, fold, effect, fault, role, builder, entitlement, reader and documentation. Its acceptance and fault witnesses exist before it is dispatched. Mechanical work, guards, instruments and each incompatible wire change are separate changes, and the normal test, review, approval and merge rules hold for all of them.

**Required.** Before this section is decided, its title, its §28 index row, every reference, the worked examples and its proposal-only status are checked again. Left to other designs: pipeline orchestration, plan refinement that begins with plan review, automated checkpoints, success on empty work, real-time replies, analysis across plans, spikes whose output is only an artifact, release, and revert.
