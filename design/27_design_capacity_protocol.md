## 27. The capacity handler's protocol

Decided 2026-12-08, amended 2026-12-16. This section is the protocol a run, or any other program, speaks to the capacity handler (§13), `upstroke capacity serve` (§18). Its messages, their writer and their readers are in the library, in `src/capacity/protocol.rs`; beside them, in `src/capacity/handler.rs`, is the handler's pure decision ledger (see **The handler's first stage**); in `src/capacity_serve/client.rs` (under `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]`) is Upstroke's pure client seam (`CapacityClient`, single-private-constructor `CapacityPermit`, `PermitOutcome`, `Unreached`, `FnClient`, `acquire`, `settle`, and strict response correlation); and on Unix, the handler command `upstroke capacity serve`, its Unix domain socket listener, and the CLI client commands `upstroke capacity ask` and `upstroke capacity close` (`src/capacity_serve.rs`, §18; refused on Windows) are built. Wiring `upstroke run` and its binder to ask the handler and require `CapacityPermit` remains not built, so no run asks for capacity yet. The exchange is one line in, one line back: the caller sends a request and reads one answer (`grant`, `wait` or `deny`); later it sends a close of its grant and reads one answer (`closed` or `deny`). The handler decides and finishes each incoming line strictly before deciding the next line (single-line serialized decision order). A daemon persisting records (`upstroke capacity serve`) must durably write, flush, and sync (`write_all` + `flush` + `sync_data` to `serve.log`) every state-changing record (`grant` or `closed`) strictly **before** writing its answer line to the socket. The connection, and who may use it, are not part of version 1; the protocol authenticates nobody.

### Framing

A message is one JSON object on one line: UTF-8, with no CR and no LF anywhere in it, of at most 1,048,576 bytes. A sender writes the line, then one LF. A receiver reads through the first LF and reads the bytes before it as the line; the LF is not part of the line and is not counted. A CR is never part of a terminator: a writer on Windows writes LF alone. Input that ends with no LF is not a message, and nothing is answered. A receiver that has read more than 1,048,576 bytes with no LF answers `deny` with reason `line-too-long`, once, and reads no further line from that sender. Lines are handled in single-line serialized decision order: the handler decides and finishes one incoming line strictly before deciding the next.

A writer writes no whitespace outside a string. Inside a string it writes a quotation mark as a backslash and a quotation mark, a backslash as two backslashes, and every character below U+0020 or above U+007E as a backslash, `u` and four lowercase hex digits for each of its UTF-16 code units; it writes no short escape, and every other character as itself. A written line is therefore printable ASCII throughout. A reader takes any spelling JSON allows for a string, and spaces or tabs between the parts of a line; a number or a time it reads only as **Kinds** below says.

### Version and reading order

The member `protocol` is in every line: a whole number from 0 to 4,294,967,295, written in digits only. One number covers the whole protocol, and this section is version 1.

The library has four readers: of a request, of an answer to a request, of a close, and of an answer to a close. Each takes these steps in order, and the first check that holds decides the refusal, shown here by its reason code:

| Step | Check | Refusal |
|---|---|---|
| 1 | the line is longer than 1,048,576 bytes | `line-too-long` |
| 2 | it is not UTF-8 | `unreadable` |
| 3 | it holds a CR or an LF anywhere | `unreadable` |
| 4 | its first byte that is not a space or a tab is not an opening brace (an empty line too) | `unreadable` |
| 5 | `protocol` read alone fails: bad JSON, trailing text such as a second object, the member missing or repeated, or not a whole number from 0 to 4,294,967,295 written in digits | `unreadable` |
| 6 | `protocol` is not 1 | `unsupported-version`, carrying the version found |
| 7 | `type` read alone fails: missing, repeated or not a string | `malformed` |
| 8 | `type` is not one this reader reads | `unknown-type` |
| 9 | the whole line (including nested `Candidate` and `TokenUsage` objects): an unknown, missing, repeated or ill-typed member, a positional JSON array where an object is required, or more than 16 candidates | `malformed` |
| 10 | a value outside its kind, or a rule between members broken | `malformed` |

A refusal holds no text from the line: it is one of these five codes, and the one value it carries is the version found at step 6. Steps 5 and 7 each read one member alone and pass over the others, which must still be JSON.

### Members

Every member of a type is in every line of that type, written in the order below after `protocol` and `type`, and null only where the last column says. A line that leaves a member out is `malformed` (step 9), even where null is allowed.

| Type | Members, in order | Null, and what it means |
|---|---|---|
| `request` | `work`, `class` (tokens); `candidates` (ordered non-empty array of 1 to 16 `Candidate` objects); `expected_usd_micros` (dollars); `session`, `session_sha256` (a name) | `candidates` is never null and never empty, and inside each candidate `model` and `model_sha256` are never both null; `expected_usd_micros` null: not known; `session` and `session_sha256` both null: a new session |
| `grant` | `work`, `grant`, `agent` (tokens); `pool`, `pool_sha256` (a name); `profile` (a profile); `at`, `as_of` (times) | `agent` is never null, even on an unbound grant; `pool` and `pool_sha256` both null: no pool; `profile` null: no profile; `as_of` follows the timestamp rules below |
| `wait` | `work` (token); `until` (time); `reason` (token); `at`, `as_of` (times) | `until` is never null; `as_of` follows the timestamp rules below |
| `deny` | `work`, `reason` (tokens); `at`, `as_of` (times) | `work` null: the deny answers a line that could not be read, or a close; `as_of` follows the timestamp rules below |
| `close` | `grant` (token); `outcome` (one of `held`, `not-held`, `limited`, `not-started`, `unknown`, exactly); `cost_usd_micros` (dollars); `tokens` (`TokenUsage`); `session`, `session_sha256` (a name); `resets_at` (time) | `cost_usd_micros` null: not known, while `0` is a known zero; `tokens` null: no token counts known; `session` and `session_sha256` both null: no resulting session reported (required when `outcome` is `not-started`); `resets_at` null: no reset known |
| `closed` | `grant` (token); `at` (time) | none |

Six cross-member rules join members; a line that breaks any of them is `malformed` (step 10, with structural defects such as arrays over 16 entries, positional arrays, or missing, unknown or repeated keys refused as `malformed` at step 9):

1. **Candidate bounds, uniqueness and name exclusivity (`request.candidates`):** `candidates` holds 1 to 16 map-only `Candidate` objects (`{agent, model, model_sha256}`), every `agent` token in `candidates` is distinct (exact equality), and each candidate's `model` and `model_sha256` are never both null and never both non-null.
2. **Single candidate on resume (`request.session`):** when either `session` or `session_sha256` is non-null, `candidates` must have length 1 (`candidates.len() == 1`).
3. **Profile requires a pool (`grant.profile`):** a non-null `profile` is allowed only with a pool (`pool` or `pool_sha256` non-null).
4. **Token usage coherence (`close.tokens`):** when `tokens` is non-null, it holds at least one non-null count across its five required keys (`input`, `output`, `cache_creation_input`, `cache_read_input`, `reasoning_output`), and when both `reasoning_output` and `output` are non-null, `reasoning_output <= output`.
5. **No session on `not-started` (`close.outcome` / `close.session`):** when `outcome` is `not-started`, both `session` and `session_sha256` must be null.
6. **Reset only on `limited` (`close.outcome` / `close.resets_at`):** a non-null `resets_at` is allowed only when `outcome` is `limited`.

| Member | What it is |
|---|---|
| `work` | One piece of work on the machine, named the same each time that work asks. The caller makes it unique; the protocol cannot check that. Upstroke's own client will begin it with the run's id. |
| `class` | The kind of work the capacity is for. It may hold a slash. |
| `candidates` | An ordered, non-empty array of 1 to 16 map-only `Candidate` objects (`{agent, model, model_sha256}`) with unique exact `agent` tokens; distinct agents may offer the same model. Order breaks ties only — the handler may choose any offered candidate. A request resuming a session carries exactly one candidate. |
| `expected_usd_micros` | Nullable common grant-local API-equivalent forecast hint for the work — an estimate, never a spending authorization or guaranteed bound; null when not known. |
| `session`, `session_sha256` | In `request`, the agent session the work resumes (both null for a new session). In `close`, the nullable resulting-session identity produced or continued under the grant (required null when `outcome` is `not-started`). |
| `grant` | The grant's id, never given twice; in a close and in `closed`, the grant being closed. |
| `agent` | The agent adapter's id; pools are per agent (§13). In each `Candidate` of `request.candidates`, an offered agent. In `grant`, the granted candidate's agent — always non-null, even on an unbound grant; the model is not echoed because each `agent` in `request.candidates` is unique and therefore identifies its `(agent, model)` candidate. |
| `model`, `model_sha256` | Inside each `Candidate` of `request.candidates`, the model that candidate will run. |
| `pool`, `pool_sha256`, `profile` | The pool the grant binds, and its credential profile's path. A pool with a null profile runs under the caller's own default login for that agent. |
| `at` | By the answerer's clock, when it first gave the answer: a grant or a `closed` given again keeps the `at` it had (see **Exchanges safe to repeat**), so in `closed` it is when the close was first recorded. |
| `until` | By the answerer's clock, when to ask again. |
| `reason` | Why the answer is a wait or a deny, as a reason code (see **Kinds**). |
| `as_of` | A *fresh bucket* is a bucket for which the pool's standing carries a reading. A pool's *reading time* is the earliest provider timestamp among its fresh buckets; it exists only when the pool has at least one fresh bucket and every fresh bucket is dated. A pool with no standing, no fresh bucket (`StandingReading::Unavailable`), any undated fresh bucket or unknown budget spend has no reading time. Ordinary placement first leaves out unauthorized PAYG pools, then takes the earliest reading time across the remaining pools listed for the offered candidates, eligible or not, only when at least one pool remains and every remaining pool has a reading time. Otherwise `as_of` is `null`, including on unbound grants. Session placement uses its own rules (see **Session placement**). |
| `outcome` | How the work under the grant went: `held` (it ran to its end and its own check passed), `not-held` (it did not), `limited` (the pool refused it, with the reset when known), `not-started` (work did not start; establishes no session and conveys no positive burn) or `unknown`. The wire reader still accepts non-null `cost_usd_micros` or `tokens` on a `not-started` close; consumers treat a `not-started` close as zero burn while still comparing the exact fields on repeat checks. |
| `cost_usd_micros` | Nullable grant-local API-equivalent cost of the work under this grant: `0` is a known zero, null is not known. Callers whose agent reports cumulative session totals must difference them to report only this grant's increment, or send null. |
| `tokens` | Nullable map-only `TokenUsage` object with all five required keys (`input`, `output`, `cache_creation_input`, `cache_read_input`, `reasoning_output`). The four primary counts (`input`, `output`, `cache_creation_input`, `cache_read_input`) are disjoint grant-local counts; `reasoning_output` is an informational subset of `output` (`reasoning_output <= output` when both are non-null) and is never priced twice. |
| `resets_at` | The pool's reset, with `limited` only. |

### Kinds

| Kind | What it holds |
|---|---|
| Token | 1 to 128 bytes, each an ASCII letter, an ASCII digit or one of the seven characters full stop, underscore, colon, slash, at sign, plus sign and hyphen (`._:/@+-`); the first an ASCII letter or digit. |
| Name (a pool, model or session name) | Two members, `<x>` and `<x>_sha256`, never both non-null. `<x>` holds the exact text when its UTF-8 is at most 1,024 bytes, the empty text included. Past that `<x>` is null and `<x>_sha256` holds the SHA-256 of the text's UTF-8 bytes as 64 lowercase hex digits. Text over the bound is malformed. |
| Profile (a credential profile's path) | 1 to 98,301 bytes of any text, exact. |
| Dollars | A whole number of millionths of an API-equivalent dollar, 0 to 1,000,000,000,000, in digits. |
| Time | `YYYY-MM-DDTHH:MM:SSZ`, 1970-01-01T00:00:00Z to 9999-12-31T23:59:59Z, in that one spelling only. `SS` is `00` to `59`, so a leap second such as `2016-12-31T23:59:60Z` is malformed. |
| Candidate | A map-only JSON object with three required members, written in order: `agent` (a non-null Token), `model` and `model_sha256` (a Name, never both null and never both non-null). Positional JSON arrays, unknown, missing or repeated keys are refused as `malformed`. |
| TokenCount | A whole number of tokens, 0 to 1,000,000,000,000, in digits only (no decimals, exponents, signs or quotes). |
| TokenUsage | A map-only JSON object with five required members, written in order: `input`, `output`, `cache_creation_input`, `cache_read_input` and `reasoning_output`, each a nullable `TokenCount`. At least one count must be non-null, and when both `reasoning_output` and `output` are non-null, `reasoning_output <= output`. Positional JSON arrays, unknown, missing or repeated keys are refused as `malformed`. |

A reason is a token. The reasons are the reader's five codes above and, for an answerer, `unknown-grant`, `closed-otherwise` and `work-open` (see **Exchanges safe to repeat**). Any token reads as a reason, so a new code needs no new version. The ledger defines seven further codes (`pools-busy`, `pools-exhausted`, `session-pool-busy`, `session-pool-exhausted`, `session-pool-gone`, `session-agent-mismatch` and `grants-full`). See **The handler's first stage**.

### Exchanges safe to repeat

An answerer holds at most one open grant for a `work`. A request for a `work` whose grant is open is answered with that grant again, member for member, when its other members are the same — `class`, the exact ordered `candidates` array, `expected_usd_micros`, and `session`/`session_sha256` — and with `deny` and reason `work-open` when any of them differ (including reordered candidates). The first close of an open grant is recorded and answered `closed`, whose `at` is when that close was first recorded. A later close with the same `outcome`, `cost_usd_micros`, `tokens`, `session`/`session_sha256` and `resets_at` is answered with that `closed` again; one that differs is answered `deny` with reason `closed-otherwise` and changes nothing. A close of a grant the answerer holds no record of is answered `deny` with reason `unknown-grant`. So a caller that lost an answer sends the same line again.

### The handler's first stage

The handler's first stage is a pure decision ledger, `Ledger` in `src/capacity/handler.rs`. It is given one line at a time in single-line serialized decision order (each line decided and finished strictly before the next), the time of the decision, and the pools listed now, each an agent with a pool and that pool's profile or none, in the order listed. It opens no file or connection and reads no clock. `Ledger::decide_with_standings` also takes standings by listed-pool index. The stage 1 listener still calls `Ledger::decide` without standings.

A caller supplying standings must preserve listed order, pool identity, profile, slot and policy. Classify a numeric credits or API-key allowance as `Budgeted` before conversion (§13). If the allowance cannot be represented, or the budget lacks trusted current spend at `now`, supply `Budgeted` with `StandingReading::Unavailable` in the same slot and position. On any failed conversion keep the unavailable entry in place with its original slot and policy. If the projection cannot preserve the entries, reject it as a whole before deciding. Never substitute PAYG, drop an entry or fall back to a decision without standings. A listing alone cannot tell the ledger which policy applies.

The ledger uses each pool's supplied account slot, or a slot keyed by agent and pool digest when its standing is omitted. A slot's hold ends at the latest active hold end across its listed aliases. A close is decided as **Exchanges safe to repeat** says, and a line no reader takes is refused as **Version and reading order** says. A request is decided by the first of these steps that answers it:

1. The repeat check: when the request's `work` has an open grant, that grant is given again if the request is the same, and the request is denied `work-open` if it differs (see **Exchanges safe to repeat**).
2. With 4,096 grants open (`MAX_OPEN_GRANTS`), the request is denied `grants-full`, before any pool is chosen, any wait is given or any session is placed.
3. A request that names a session is placed by its session (**Session placement**, below) when a kept grant matches its session or places it, including denying `session-agent-mismatch` if any matching kept grant belongs to another agent.
4. Otherwise, *ordinary placement* considers each offered candidate paired with each pool listed for that candidate's agent, including pools with a null profile. A standing with `PoolRoutePolicy::Payg { paid_authorized: false }` excludes that pool from placement. If no offered candidate has any listed pool, the first candidate gets an unbound grant (`pool`, `pool_sha256` and `profile` all null) under the caller's default login. Any listed pool for an offered candidate, including an excluded PAYG pool, rules out this fallback.

   In ordinary and session placement alike, a budgeted pool's only applicable bucket is `(Month, Budget)`, for every agent. `PoolStanding::from_calibrated` recognizes `Budgeted` on a `Credits` or `ApiKey` pool with `monthly_allowance_micros: Some(_)`, including `Some(0)`. With `None` it would return a PAYG policy even if a numeric allowance was lost upstream. The supplier must handle that loss before using this conversion. A subscription pool's applicable buckets are its agent's buckets for the candidate model, never a month or budget bucket. A PAYG, unmetered or request pool, and a pool with no standing, has no applicable bucket.

   **Spend required in both placements.** For a budgeted pool the supplier validates the current amount against its sources (§13). The ledger requires a `StandingReading::Fresh` reading with a matching `(Month, Budget)` bucket carrying `monthly_spent_micros`. `PoolStanding::from_calibrated` retains that amount only for a budget bucket whose routing capacity equals the configured allowance. The ledger treats spend as unknown if the reading is unavailable, the matching bucket is missing or the exact amount is absent, even if a percentage or timestamp is present. Such a budget has no reading time or usable reset. A calibrated budget with known spend is also undated (`as_of: null`) and has no reset. The ledger cannot deduce source identity, age or month from the projection.

   For an ordinary placement with unknown budget spend, an active slot hold supplies the retry time. Without a hold the placement is blocked indefinitely, including at the hold's end if spend remains unknown. No forecast, reserve setting or pending balance changes that result.

   For each fresh applicable subscription bucket, `open_bp = BP_SCALE.saturating_sub(used_bp).saturating_sub(reserve_bp)`. The ledger computes `raw = route_capacity_micros * open_bp / BP_SCALE` with `BP_SCALE = 10_000` and integer division. Calibrated subscriptions retain their $1.00 routing floor (`MIN_CAPACITY_MICROS`). For a budget with known spend, `route_capacity_micros` is the configured allowance with no $1.00 floor. Use `raw = (route_capacity_micros * BP_SCALE.saturating_sub(reserve_bp) / BP_SCALE).saturating_sub(monthly_spent_micros)` even if `used_bp` rounds up to 10,000.

   Effective headroom `open` is `raw` less unsettled draw in that account slot and bucket, saturating at zero and yielding zero on draw-sum overflow. For known spend the pure ledger keeps the same cutoff for ordinary and bound placement. The draw includes open grants, and retained closes only when recorded strictly after `obs_time.saturating_sub(SETTLE_LAG_SECS)` (a 300-second lag), with `obs_time` taken from the pool's `as_of` or its receipt time if undated. An open grant draws its forecast. In a draw, a forecast of 0 counts as 0 and an absent forecast counts as the $2 API-equivalent default. A retained `not-started` close draws 0. A retained close with complete burn draws that burn in place of the forecast, even when the burn is below the forecast or is 0. A retained close that reports every primary token count (Antigravity may leave out cache writes) and no cost, for a model with an exact rate, draws the price of those counts at the model's highest listed write rate, in place of the forecast. Where a model costs more above a listed request size and the close's whole input (uncached, cache-write and cache-read counts added) is over it, that price uses the model's higher rates for every token, because one request may have held them all. The same price caps the cost that a `claude-code` close reports with complete counts. The burn is then the smaller of the cost and that price, rounded down, and a close whose cost is cut this way draws the price instead. The burn is unknown only if the lowest price of the counts, with cache writes at the model's lowest listed write rate and every token at its lower rates, is over $1,000,000 after rounding down to a whole micro-dollar. A highest price over that amount leaves the cost as reported. Any other retained close with a burn lower bound draws the larger of the forecast and the lower bound, for every model, so partial counts without an accepted cost never lower the draw below the forecast. Any other retained close with unknown burn draws the largest of three amounts: the forecast, the reported cost (0 if absent), and the price of the reported token counts at the granted model's exact rate (0 if there are no token counts or no exact rate). Neither token price is capped. In a draw, a token price rounds up to a whole micro-dollar, so draws that are added together never fall short of the exact prices. Burn evidence rounds it down. If computing either overflows, the bucket has no headroom, as on draw-sum overflow. Version 1 does not report how long a cache write was kept, so a lower bound, or the token price among those three amounts, counts it at the model's lowest listed write rate. Nor does it report the size of a single request. Where a model costs more above a listed size, both amounts use its lower rates, and a token price is a complete burn only if the close's whole input is within that size. Otherwise it is a lower bound. It is also a lower bound if the close has cache writes and the model lists more than one write rate, even if both prices round to the same micro-dollar. If a close reports reasoning output but no output total, both amounts count the reasoning output as the total, because the total cannot be less. The amounts for one grant are never added together. Each grant draws once per applicable slot and bucket, and the draws of different grants are summed.

   **Settlement before live use.** For a monthly bucket the calibrator currently sets receipt to projection time. Applying the ledger's rule to a new projection of the same observation can therefore drop a retained close once the projection is 300 seconds past the close. This is a limitation of that input. Polling, projecting or restarting cannot establish settlement. A live supplier must keep each applicable retained draw pending until a trusted spend observation covers it. If the cutoff would omit such a draw without that evidence, the supplier must withhold the budget reading for both placements.

   An open or retained closed grant draws only through the listed pool its own binding names (same agent, pool digest and profile): on that pool's account slot, in that pool's applicable buckets for the granted model, once per slot and bucket, so aliases of one slot share one draw. A grant bound to a subscription pool never draws on a `(Month, Budget)` bucket of the same slot, and a grant whose binding matches no listed pool draws on nothing.

   For placements with headroom readings, any fresh applicable bucket with `open == 0` blocks placement. This includes `used_bp + reserve_bp >= 10_000` on a subscription, known spend reaching the spendable allowance on a budget, draw consuming the headroom, truncation to zero or zero supplied capacity. An active slot hold (`hold_end > now`) also blocks the placement. If any blocking bucket lacks a reset strictly after `now`, the placement is blocked indefinitely. An ordinary placement on a known exhausted budget with no reset therefore stays blocked indefinitely even with an active hold. When all blockers have a future end, the placement's retry time is the latest of those ends.

   Only placements with no blockers receive a fit rank. Rank `0` has a positive `min_open` at least as large as `need`. Rank `1` has `0 < min_open < need`. Rank `2` applies only to a non-budgeted placement with no fresh applicable buckets because a standing was omitted or unavailable, or because none of its fresh buckets applies to the candidate model. `min_open` is the minimum `open` across fresh applicable buckets. `need` is the request forecast when present, otherwise the median of positive complete burns and burn lower bounds among retained closes of the same class, or the $2 API-equivalent default if there are none.

   The ledger grants the eligible placement with the smallest six-tuple (§13). If none is eligible and any non-excluded listed placement has a dated retry, it waits with reason `pools-busy` until the earliest such retry. If all listed placements are blocked or excluded and there is no dated retry, it denies `pools-exhausted`.

   Ordinary placement first leaves out unauthorized PAYG pools, then takes the earliest reading time (see **Members**) across the remaining pools listed for the offered candidates, eligible or not, only when at least one pool remains and every remaining pool has a reading time. Otherwise `as_of` is `null`, including on unbound grants.

**Grants kept.** At most 4,096 closed grants are kept (`MAX_CLOSED_GRANTS`) for close-repeat lookup and session placement; past that, the grant closed first in ledger order is dropped. A *kept* grant is an open one, or a closed one not yet dropped. A dropped grant is one the answerer holds no grant record of: its close is answered `unknown-grant` and it places no session, while any still-active rate-limit hold it recorded stays in the dedicated active-holds table until expiry (**Holds**, below). Grant ids count every grant given, from `g-0001`, in decimal with at least four digits, and that count is kept apart from all collections, so no id is given twice.

**Session placement.** A *place* is what a grant bound: its granted `agent`, together with its pool (compared by SHA-256) and exact profile, or no pool. A request that names a session carries exactly one candidate (`req_agent = candidates[0].agent`). Across all kept grants (open grants, plus closed grants whose `outcome` is not `not-started`), the handler resolves session placement as follows:

1. **Global `by_session` lookup:** match every kept non-`not-started` grant across **all** agents whose `request.session` OR `close.session` equals the requested session by SHA-256. If **any** matching grant has `grant.agent != req_agent` (including when two kept grants reported the same session under conflicting agents), deny immediately with reason `session-agent-mismatch` — before consulting any pool list or issuing an unbound grant. Otherwise, if one or more kept grants matched, take the place of the latest such grant (the one given last).
2. **Same-agent `by_work` fallback:** only when no kept non-`not-started` grant matched the session globally, take the place of the latest kept non-`not-started` grant whose `grant.agent == req_agent` and whose `request.work` equals the request's `work`.
3. Otherwise there is no place, and the request gets ordinary placement.

Global cross-agent session matching assumes session identifiers are adapter-unique (such as UUIDs or ULIDs); callers whose adapter or environment can emit non-unique local session ids must namespace them (for example, by prefixing the adapter id) before sending them, or two agents reusing the same session id will trigger `session-agent-mismatch`.

When a place is found (necessarily for `req_agent`), a place with no pool is granted no pool (`agent = req_agent`, `as_of = null`), whatever is listed now. For a place with a pool, the first listed entry of `req_agent` with that pool name, compared by SHA-256, decides. With no such entry or a different profile on the first entry, the ledger denies `session-pool-gone`. With an active hold on the matching entry's account slot, it waits `until` the hold's end with reason `session-pool-busy` and `as_of: null`.

With no active slot hold, a budgeted pool with unknown spend denies `session-pool-exhausted` with `as_of: null`. A retry after a hold must pass the same check. With known spend, the budget bucket blocks the session when `open == 0`, computed as in ordinary placement with `reserve_bp` taken as `0`. The session counts the same per-grant draws with the same cutoff as ordinary placement, including any retained close of its own, and the same overflows leave it no headroom. The session can use the full unspent allowance less unsettled draw, even when the forecast exceeds that remainder.

On a subscription pool, a fresh applicable bucket blocks the session at `used_bp >= 10_000`, independently of reserve and unsettled draw. For either policy, if any blocking bucket lacks a reset strictly after `now`, the ledger denies `session-pool-exhausted`. If there are blocking buckets and all have a future reset, it waits until the latest such reset with reason `session-pool-busy`. With no blocker the ledger grants the matching entry. This includes pools with no applicable bucket, since the PAYG exclusion applies only to ordinary placement. These decisions carry the matching pool's reading time (see **Members**), or `null` when it has none. A bound session never substitutes another pool or alias.

**Holds.** A pool is held by a close whose outcome is `limited` and whose grant bound a pool. Active rate-limit holds are stored in a dedicated table keyed by `(grant.agent, pool_sha256)`, separate from the bounded closed-grant ring, so evicting a closed grant past `MAX_CLOSED_GRANTS` never drops a still-active hold. Such a close computes a hold end of `resets_at` when that is strictly after the `at` of its `closed` answer; otherwise, with no reset or with a reset not after that `at`, it computes `at` plus 600 seconds, and records no hold when that is past 9999-12-31T23:59:59Z. Whenever an open grant closes at `closed.at`, any table entry whose hold end is at or before `closed.at` is pruned first; then, if the closing grant computes a hold, an entry for `(grant.agent, pool_sha256)` is inserted or lengthened only by a strictly later end (a later close never shortens an existing hold). The pool is held at a decision time while its entry's end is strictly after that time. No 120-second margin is added to a hold (a run's own wait goes to two minutes past a known reset, §13), and no other outcome holds a pool.

**Records.** Every decision gives a record: a request or a close with its answer, or a refusal with its time. A daemon persisting records (`upstroke capacity serve`) must durably write, flush, and sync (`write_all` + `flush` + `sync_data` to `serve.log`) every state-changing record (`grant` or `closed`) strictly **before** writing its answer line to the socket; waits, denies, refusals and exact repeats do not mutate the ledger and may be omitted (stage 1 of `upstroke capacity serve` persists every record), and if the durable write fails, the daemon sends nothing and stops so persisted history is rebuilt with `Ledger::replay`. `Ledger::apply` follows only a record the ledger could have written, as far as its own state shows, takes a wait, a deny, a refusal or an exact repeat as changing nothing, and reads no pool list. For a new grant, `apply` verifies the next grant id, open-grant capacity, `grant.work == request.work`, `grant.agent` membership in `request.candidates`, that any unbound grant binds `request.candidates.first().agent`, that `(grant.agent, pool_sha256)` is not actively held at `grant.at`, and that session placement neither mismatches (`session-agent-mismatch`) nor disagrees with the grant's `agent` or `binding`. `Ledger::replay` accepts each recorded `as_of` as an `Option<Time>`. It applies records in order from an empty ledger and stops at the first it cannot follow, validating recorded grants against the ledger's invariants without consulting current `pools.toml`, live standings, or later policy or ranking changes.

In stage 1, `upstroke capacity serve` persists `serve.log` in a `log_version: 1` JSONL format: one printable-ASCII JSON object per LF-terminated line (strict duplicate-free JSON at every depth, no unknown or cross-kind outer fields, no embedded CR or LF, at most `2 * 1,048,576 + 4,096` bytes per line excluding LF, and zero raw refused input bytes). Every persisted line takes one of three shapes:

- `{"log_version":1,"kind":"asked","request":<request>,"answer":<answer>}`
- `{"log_version":1,"kind":"closed","close":<close>,"answer":<close-answer>}`
- `{"log_version":1,"kind":"refused","refusal":"<reason>","found":<version|null>,"at":"<RFC3339-UTC>","answer":<deny-answer>}` — `refusal` is one of the five reader refusal codes above, `found` holds the integer version (`!= 1`) for `unsupported-version` and `null` for the other four codes, `at` is the canonical UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`), and `answer` is the matching synthesized `deny` answer (`work: null`); no raw input bytes are recorded.

On startup, if `serve.log` ends with an unterminated trailing line without LF, `upstroke capacity serve` decodes and replays the complete LF-terminated prefix and then truncates the torn tail, fsyncs both `serve.log` and its serve directory, and emits a `warning:` on stderr before binding `serve.sock`; any corrupt complete line, unsupported `log_version`, unknown kind, or unfollowable record fails closed before mutating `serve.log` or binding `serve.sock`.

**Reason codes.** The ledger defines seven additional codes.

| Code | Answer | When |
|---|---|---|
| `pools-busy` | `wait` | no eligible ordinary placement and at least one non-excluded listed placement has a dated retry. `until` is the earliest such retry |
| `session-pool-busy` | `wait` | an active hold covers the session's account slot (`until` is the hold's end), or with no active hold, one or more fresh applicable buckets block the session (**Session placement**) and all have a future reset (`until` is the latest reset) |
| `session-pool-gone` | `deny` | the session's pool is not listed for its agent now, or its first listed entry has another profile |
| `session-agent-mismatch` | `deny` | a kept non-`not-started` grant matching the requested session (by `request.session` or `close.session`) belongs to another agent, or kept grants conflict on which agent owns that session |
| `grants-full` | `deny` | 4,096 grants are open and the repeat check did not answer |
| `pools-exhausted` | `deny` | at least one offered candidate has a listed pool, all listed placements are blocked or excluded, and none of the blocked placements has a dated retry. This includes an unheld budget with unknown spend as the only listed placement |
| `session-pool-exhausted` | `deny` | the session's listed pool has no active slot hold and either its budget spend is unknown or a fresh applicable bucket that blocks the session (**Session placement**) lacks a reset strictly after `now` |

A wait while every listed pool of the offered candidates is held:

```json
{"protocol":1,"type":"wait","work":"run-01m9:test","until":"2026-12-08T09:00:00Z","reason":"pools-busy","at":"2026-12-08T04:30:00Z","as_of":null}
```

A wait while the pool a session is placed on is held:

```json
{"protocol":1,"type":"wait","work":"run-01m9:resume","until":"2026-12-08T09:00:00Z","reason":"session-pool-busy","at":"2026-12-08T04:30:00Z","as_of":null}
```

A deny of a session whose pool is no longer listed as it was granted:

```json
{"protocol":1,"type":"deny","work":"run-01m9:resume","reason":"session-pool-gone","at":"2026-12-08T04:30:00Z","as_of":null}
```

A deny of a session requested under another agent:

```json
{"protocol":1,"type":"deny","work":"run-01m9:resume","reason":"session-agent-mismatch","at":"2026-12-08T04:30:00Z","as_of":null}
```

A deny while 4,096 grants are open:

```json
{"protocol":1,"type":"deny","work":"run-01m9:next","reason":"grants-full","at":"2026-12-08T04:30:00Z","as_of":null}
```

A deny when standings leave every listed pool ineligible with no known time to retry:

```json
{"protocol":1,"type":"deny","work":"run-01m9:test","reason":"pools-exhausted","at":"2026-12-08T04:30:00Z","as_of":"2026-12-08T04:25:12Z"}
```

A deny when the session's pool has a fully used applicable bucket with no known future reset:

```json
{"protocol":1,"type":"deny","work":"run-01m9:resume","reason":"session-pool-exhausted","at":"2026-12-08T04:30:00Z","as_of":"2026-12-08T04:25:12Z"}
```

A deny of a close of a grant the ledger holds no record of, such as a dropped one:

```json
{"protocol":1,"type":"deny","work":null,"reason":"unknown-grant","at":"2026-12-08T04:30:00Z","as_of":null}
```

**Limits of the first stage.**

- A work granted on two places for the same agent, neither grant closed `not-started` (a grant closed `unknown` counts), where neither close reported `close.session`, that first names a session made on the earlier place is sent to the later one by the `by_work` fallback; reporting `close.session` on the creating close pins it to the earlier place directly.
- A session first named by a work that did not make it, when the creating grant did not report `close.session` (or was evicted past `MAX_CLOSED_GRANTS`), is placed by that work's own same-agent grants, or by ordinary placement.
- Because session placement follows the latest matching kept grant not closed `not-started` ("latest grant wins"), a failed resume granted on another pool (for example while the creating grant is still open and its pool is held) that closes `not-held` or `unknown` takes over later resumes of that session until those grants are evicted; callers avoid this by closing a resume that never started work as `not-started`.
- A session name is taken as one session globally across all agents: copied credential profiles that share a session id on the same agent are not told apart, and non-unique local session ids shared across different agents trigger `session-agent-mismatch` unless the caller namespaces them before sending.
- A session never seen, or whose grants were all dropped, gets step 2 of session placement, its work's latest kept grant for that agent, when its work has one, and ordinary placement otherwise.
- The sessions of a pool renamed, or re-pointed to another profile, are denied `session-pool-gone` until the entry is restored.
- A place is the binding's text: a profile's symlink re-pointed on disk, or a change of the caller's default login, is not seen.
- A close carries no time of its own, so one whose `closed` `at` is not before its reset holds for 600 seconds; and a close holds its pool for as long as its `resets_at` says, however far ahead, surviving closed-grant eviction until its end passes (and pruned from the active-holds table when a later close's `closed.at` reaches or passes that end).
- Recorded holds are keyed by `(grant.agent, pool_sha256)`. Standings let listed aliases share a hold through their account slot.
- A caller that opens 4,096 grants and closes none stops all new work, with `grants-full`, until grants are closed. Grant and session lookups are linear in the grants kept.
- `apply` and `replay` validate recorded grants against ledger history alone. They check `grant.agent` membership, the unbound first-candidate rule, recorded holds and session placement independently of current listings, placement rank, or time monotonicity.
- `Ledger::replay` starts from an empty ledger and requires every grant id from `g-0001` in order with no checkpoint, so while waits, denies, refusals and exact repeats may be omitted, the stored history of grants and their closes must be kept whole and grows without bound as grants are given.
- The ledger validates and preserves `expected_usd_micros`, `cost_usd_micros` and `tokens` (including on repeat checks). Ordinary placement uses these fields to forecast burn and account for unsettled draw, and session placement on a budgeted pool uses them for unsettled draw. No combination of these fields establishes monthly spend. The decision rules for supplied standings leave version 1 messages, reason codes, repeats and replay unchanged.

### Changing version 1

From the first release that ships `capacity serve`, version 1 is fixed. Any change after which a line one side may write under version 1 is refused, or read with another meaning, by the other side needs a new version number, in either direction: the changed reader with the earlier writer, or the earlier reader with the changed writer. A bound narrowed or widened is such a change; a new reason code is not. Until that release, version 1 is this section on master, and it may change under the same number with a changelog line.

- **2026-12-16:** replaced single request `agent`/`model` with ordered `candidates` (1 to 16), added non-null `agent` to `grant`, added `tokens` and `session`/`session_sha256` to `close`, added `session-agent-mismatch`, and separated active rate-limit holds from closed-grant eviction.

### Limits

Every bound of version 1:

| What | Bound |
|---|---|
| A line | at most 1,048,576 bytes, its LF not counted |
| The version | a whole number from 0 to 4,294,967,295 |
| A token | 1 to 128 bytes |
| A name's text | at most 1,024 bytes of UTF-8; past that, the name is sent as its SHA-256 |
| A profile | 1 to 98,301 bytes |
| Candidates | 1 to 16 |
| Dollars | 0 to 1,000,000,000,000 millionths, that is $0 to $1,000,000 |
| Token count | 0 to 1,000,000,000,000 |
| A time | 1970-01-01T00:00:00Z to 9999-12-31T23:59:59Z, in whole seconds |

A name sent by its digest cannot be shown as text. When a pool is granted with no profile, the answerer's readings are of its own default login, and nothing shows that the caller's is the same. A cost above $1,000,000 or a token count above 1,000,000,000,000 cannot be written, and a reset the caller cannot read as a time is sent as null. An answerer that no longer holds a grant's record answers `unknown-grant`. Not in version 1: how a dead holder's grant ends, renewal, a handshake, effort, pool units, and the reading itself. `upstroke capacity serve` exists with its `--pools` and `--dir` help text (§18; it does not restate these protocol limits); `upstroke capacity ask` and `upstroke capacity close` also exist (§18; their flag help notes `0..=1000000000000` on `--expected-usd-micros`, `--cost-usd-micros`, and the four primary token-count flags, 64-character lowercase SHA-256 digests, and cross-flag rules, without restating the full table of wire limits above); wiring `upstroke run` and its binder to require `CapacityPermit` remains not built.

### Upstroke's own client (CLI client and pure seam built; run wiring not built)

1. **Trait, transport, and strict response correlation (built).** In pure, `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]` `src/capacity_serve/client.rs` (re-exported from `src/capacity_serve.rs`), `CapacityClient: Send + Sync` is a trait with one method per exchange over these types only: `ask(&self, request: &Request) -> Result<Answer, Unreached>` and `close(&self, close: &Close) -> Result<CloseAnswer, Unreached>`, paired with the pure function-backed adapter `FnClient` and the correlating helpers `acquire(&dyn CapacityClient, &Request) -> Result<PermitOutcome, Unreached>` and `settle(&dyn CapacityClient, &Close) -> Result<CloseAnswer, Unreached>`. `Unreached` means no correlated version-1 answer was read: invalid socket path, handler not running, insecure socket or parent directory, peer-UID mismatch, overlong request, timeout, lost or truncated reply, a line the reader refused, an uncorrelated reply (`Unreached::Uncorrelated`), socket I/O error, or unsupported platform. In particular, `upstroke capacity serve`'s silent-close conditions (§18 — exceeding the 64-connection ceiling, failing to spawn a connection worker thread, stalling past the 5-second line read deadline or 5-second reply write timeout, or closing before LF) deliver no version-1 answer and are therefore observed by clients as `Unreached`. `Unreached` is never made into a `deny`: a deny is the handler's decision, and `Unreached` is what §13's fallback, or its wait, acts on. After it, the same request or close may be sent again (see **Exchanges safe to repeat**). Both `acquire`/`settle` and the hardened Unix-socket client transport (`capacity_serve::ask`/`close`, exposed on the CLI as `upstroke capacity ask` and `upstroke capacity close`, §18; returning `Unreached::UnsupportedPlatform` on Windows) enforce strict response correlation, returning `Unreached::Uncorrelated` if: a `grant` names a different `work` or an `agent` not offered in `request.candidates()`; a `wait` names a different `work`; a `deny` names a different `work` or carries `work: null` with a reason outside the exact five-code protocol reader refusal allowlist (`line-too-long`, `unreadable`, `unsupported-version`, `unknown-type`, `malformed`); or a `closed` answer names a different `grant` than `close.grant()`. Because a Protocol v1 `close` deny carries `work: null` and no `grant` field, every valid parsed `CloseAnswer::Deny(_)` correlates and is returned as `Ok(CloseAnswer::Deny(_))`.
2. **Run binding test (unit seam built; `upstroke run` wiring not built).** Unit tests in `src/capacity_serve/client.rs` install a `FnClient` that grants a non-first offered agent, pool, and profile under a distinct grant id and assert that `acquire` mints a `CapacityPermit` carrying that granted `agent`, matched candidate, binding, and grant id. Once `upstroke run` is wired to the client, its engine test installs a client that grants an offered agent, pool, and profile the run's own policy would not choose, under a grant id no other gives, and asserts that the worker started under that granted agent (`grant.agent`) and profile and that the attempt recorded that pool and that id. That test fails if the run picks its agent before asking, or asks, records the id, and binds by its own policy.
3. **Single-private-constructor permit (type built; `upstroke run` wiring not built).** `CapacityPermit` — returned inside `PermitOutcome::Granted(CapacityPermit)` solely by `correlate_answer` / `acquire` — has its one constructor private to `src/capacity_serve/client.rs`. Once wired, the engine starts a worker only from a `CapacityPermit`.

### Examples

One line of each type, as the writer writes it.

A request resuming a session whose name holds a character outside printable ASCII (one candidate):

```json
{"protocol":1,"type":"request","work":"run-01m9:build","class":"implement","candidates":[{"agent":"claude-code","model":"claude-opus-5-5","model_sha256":null}],"expected_usd_micros":2500000,"session":"sess-\u00dcNI-0042","session_sha256":null}
```

A fresh request offering two candidates:

```json
{"protocol":1,"type":"request","work":"run-01m9:implement","class":"implement","candidates":[{"agent":"claude-code","model":"claude-opus-5-5","model_sha256":null},{"agent":"antigravity","model":"claude-opus-5-5","model_sha256":null}],"expected_usd_micros":2500000,"session":null,"session_sha256":null}
```

The grant answering the first request, naming the granted agent and binding a pool and its profile:

```json
{"protocol":1,"type":"grant","work":"run-01m9:build","grant":"g-0001","agent":"claude-code","pool":"claude-max-b","pool_sha256":null,"profile":"C:\\Users\\ci\\.claude-b","at":"2026-12-08T04:30:00Z","as_of":"2026-12-08T04:25:12Z"}
```

A wait, with a reason the handler defines:

```json
{"protocol":1,"type":"wait","work":"run-01m9:build","until":"2026-12-08T09:00:00Z","reason":"pools-busy","at":"2026-12-08T04:30:00Z","as_of":null}
```

A deny of a repeated request for that work whose members differ:

```json
{"protocol":1,"type":"deny","work":"run-01m9:build","reason":"work-open","at":"2026-12-08T04:31:00Z","as_of":null}
```

A close of the grant, limited by its pool, with its cost, token counts, session and the pool's reset:

```json
{"protocol":1,"type":"close","grant":"g-0001","outcome":"limited","cost_usd_micros":2193900,"tokens":{"input":42000,"output":8500,"cache_creation_input":12000,"cache_read_input":310000,"reasoning_output":null},"session":"sess-\u00dcNI-0042","session_sha256":null,"resets_at":"2026-12-08T09:00:00Z"}
```

The closed answer to that close:

```json
{"protocol":1,"type":"closed","grant":"g-0001","at":"2026-12-08T05:10:00Z"}
```
