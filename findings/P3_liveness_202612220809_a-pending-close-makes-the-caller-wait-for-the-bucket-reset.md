---
id: PR775-WAIT-OUTLASTS-SETTLEMENT
severity: P3
disposition: deferred
category: liveness
pr: 775
reviewed_sha: 1b5ece1f0be76f2c9f541366d6af1277dada6aa0
location: src/capacity/handler.rs:1212
provenance: introduced_by_feature
first_bad: 4ab840337b24cc11be3665f6473beb8a4c9221d3
guard: the change that first passes meter readings to the live listener
---

# A close whose spend is still pending makes the next request wait for the bucket's reset

## Failure sequence

Raised by #775's second regression review at `1b5ece1f`, as a P3.

1. A close reports tokens that price only part of its burn. Until its spend settles it draws at
   least its forecast (`retained_draw`, `src/capacity/handler.rs:1261`).
2. That forecast uses up a bucket that resets in six days.
3. The next request finds no headroom. The bucket's reset is recorded as the blocker's end
   (`src/capacity/handler.rs:1212`), so the answer is a wait, `pools-busy`, until that reset. If the
   bucket has no future reset, the answer is a denial, `pools-exhausted`.
4. The close settles as soon as a reading taken at least 300 seconds after it arrives. The same
   request would then be granted, but a caller that obeys `until` stays idle for six days.

The live listener passes no meter readings today, so no live request reaches step 2.

## Reproduction

One scratch test, the same file on both trees, asked before and after such a reading:

| Bucket's reset | Master `7af5db59`, before | `1b5ece1f`, before | Both, after |
|---|---|---|---|
| in six days | granted | wait, `pools-busy`, 518,399 seconds | granted |
| none | granted | denied, `pools-exhausted` | granted |

Open grants, and closes whose burn is unknown, already get the six-day wait on master. #775 only
adds the closes that report part of their burn.

## What the change that takes this up should do

`design/27_design_capacity_protocol.md` sets the wait to the latest end among the blockers, and
defines `until` as "when to ask again". Decide the wait in the task that replaces `ledger.decide`,
and change the design with it:

- If only unsettled closes fill a bucket, the time to ask again is 300 seconds after the latest of
  those closes, not the reset.
- An open grant has no such date, so the change must choose one.
- Callers only obey `until`, so work on the calling side waits for this.
