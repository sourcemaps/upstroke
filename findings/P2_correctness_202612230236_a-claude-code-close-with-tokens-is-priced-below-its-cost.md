---
id: CLAUDE-CLOSE-TAKES-THE-LOWER-AMOUNT
severity: P2
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 9bdb7b74eb64e0c6a61d52bea8789528eb6845a6
location: src/capacity/calibrate.rs:509
provenance: pre_existing
first_bad: 3bf433da9ff34406c41c9b13f1c3f3d37c5d11e7
guard: the change that makes Upstroke send a close for each agent process
---

# A Claude Code close that carries tokens is priced below its cost

## Failure sequence

1. A Claude Code process works through several turns and a subagent. It reports a cost of $3.00.
   Its token counts cover only the last turn of the main conversation: 1,000 input, 5,000 output,
   10,000 cache-write and 80,000 cache-read tokens.
2. A caller sends both numbers in one `close`, as `upstroke capacity close` allows with
   `--cost-usd-micros` and the four token options. For `claude-opus-5-5` those counts are worth at
   most $0.20.
3. All four counts are there, so `evidence_at_rates` in `src/capacity/calibrate.rs` takes the lower
   amount: `Complete(200000)`. The grant counts as $0.20, although it cost $3.00.
4. Until the provider's next reading, the pool seems to have $2.80 more room than it has. The
   calibration divides the burn by the share of the window that it moved, so it also learns an
   allowance that is too small.

A close with the same counts and no cost is wrong in the same direction. `retained_draw` in
`src/capacity/handler.rs` then books the counts' highest price, $0.20, in place of the forecast.

The rule was written to catch a cost that is too high, such as a session's running total. It holds
only if the counts cover everything the cost covers, and Claude Code's do not.

Upstroke itself sends no close for its agent processes yet. When it does, it sends the cost alone.

## What the change that takes this up should do

- Take the reported cost of a Claude Code close when there is one, and do not lower it by the price
  of its counts. Or refuse a Claude Code close that carries both.
- Do not treat Claude Code's counts without a cost as an upper limit of what the process cost.
- Correct the tests that expect the lower amount: `full_tokens` with the cost 1,800,000 in
  `src/capacity/calibrate/tests/pricing.rs`.
- Until then, a caller sends Claude Code's cost without its counts.
