## 28. Agent roles within one run

**Proposed on 2026-12-14; not decided and not built.** This section proposes who decides what inside one run once more than one model role takes part in a task: the owner, the run, the worker, the task reviewer, and a bounded answering role that may answer a worker's factual question before the owner is asked. Nothing here binds until it is decided: §1 to §27 describe the product as they stand, and this section edits none of them. Every statement carries one of three labels. **Built** is what master does now, with the source that does it, checked at `f13681a4`. **Required** binds any build of this proposal, whatever mechanism meets it. **Candidate** is one mechanism that would meet a requirement and may be replaced; a spelling, a lock or a number marked as a proposal is to be verified, not settled. The cuts it would be built in, their recovery and their acceptance cases are not written yet.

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
