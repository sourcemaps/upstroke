---
id: PR772-STALE-CALIBRATION-PRICES
severity: P2
disposition: deferred
category: correctness
pr: 772
reviewed_sha: 85ba38010b8d5be6e1a445928afa2486169b7f6c
location: src/capacity/calibrate.rs:38
provenance: introduced_by_feature
first_bad: 8ff8de61f59ad951c776ce2a0cf2a0b7b8d70778
guard: the change that stamps calibration samples with where they came from, before any production code writes `calibration.json`
---

# Stored calibration samples keep the old Claude prices

## Failure sequence

Raised by #772's frontier review at `85ba3801`, as a P2.

1. A calibration sample holds the dollars that moved a usage meter. They are priced when the sample
   is taken. The token counts behind them are not kept, so nothing can price the sample again.
2. #772 corrects the prices of Sonnet 5 and Sonnet 5.5, and changes which closes count as complete
   evidence. `CALC_VERSION` (`src/capacity/calibrate.rs:38`) stays at 1.
3. A `calibration.json` written before #772 therefore still loads, and its samples are used beside
   new ones until they expire, up to 14 days later.

No production code writes `calibration.json` today. Only tests do. `load_pooled_report` would read
such a file if one were there.

## Reproduction

One scratch test on both trees. A Sonnet 5 close of 100,000 input tokens settles while the five-hour
meter moves by 1,000 basis points. The second row loads the file that master wrote.

| Sample taken by | Read by | Recent yield |
|---|---|---|
| Master `754ba821` | master `754ba821` | $3 |
| Master `754ba821` | `85ba3801` | $3 |
| `85ba3801` | `85ba3801` | $2 |

## What the change that takes this up should do

Before any production code writes `calibration.json`:

- Raise `CALC_VERSION` to 2 or higher.
- Show in a test that a version 1 file is refused.
- From then on, raise it again with every change to the rates or to the evidence rules.
