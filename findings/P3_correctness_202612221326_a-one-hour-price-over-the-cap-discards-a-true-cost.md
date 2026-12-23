---
id: PR772-COMPLETE-WRITE-CAP
severity: P3
disposition: deferred
category: correctness
pr: 772
reviewed_sha: 85ba38010b8d5be6e1a445928afa2486169b7f6c
location: src/capacity/calibrate.rs:394
provenance: pre_existing
first_bad: 3bf433da9ff34406c41c9b13f1c3f3d37c5d11e7
guard: the change that first passes meter readings to the live listener
---

# A one-hour price over the burn cap discards a true cost

## Failure sequence

Raised by #772's frontier review at `85ba3801`, as a P3.

1. A Claude Code close reports a cost of $750,000 and 150 billion cache-write tokens. That is their
   exact price if the writes were kept for five minutes. Its other three counts are 0.
2. All four counts are there, so `evidence_at_rates` (`src/capacity/calibrate.rs:394`) compares the
   cost with the one-hour price. That price is $1.2M, over the cap of $1M for one grant
   (`MAX_GRANT_BURN_MICROS`), so `price_tokens` returns nothing.
3. The evidence becomes `Unknown`, although the cost is under the cap and matches the tokens. The
   median and the calibration do not learn from the close, and until its spend settles it draws at
   least its forecast.

The live listener passes no meter readings today, so no live placement depends on step 3's draw. No
real close is likely to come near these amounts.

## Reproduction

One scratch test, the same file on both trees, for `claude-opus-5-5`:

| Counts in the close | Master `754ba821` | `85ba3801` |
|---|---|---|
| cache writes only | `Unknown` | `Complete(750000000000)` |
| cache writes, and 0 for the other three | `Unknown` | `Unknown` |

## What the change that takes this up should do

- Compare the reported cost with the one-hour price before that price is capped, and keep the cost
  when it is the smaller of the two.
- Keep counting a cost above the one-hour price as that price, and keep `Unknown` when the price
  itself overflows.
