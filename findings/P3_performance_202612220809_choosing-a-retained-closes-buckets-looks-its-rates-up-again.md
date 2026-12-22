---
id: PR775-BUCKET-RATE-LOOKUP
severity: P3
disposition: deferred
category: performance
pr: 775
reviewed_sha: 1b5ece1f0be76f2c9f541366d6af1277dada6aa0
location: src/capacity/calibrate.rs:592
provenance: pre_existing
first_bad: ea3265185c60b40545ea288305a35a1d82911b42
guard: the change that first passes meter readings to the live listener
---

# Choosing a retained close's buckets looks its model's rates up again

## Failure sequence

Found while the rate lookups of #775 were counted.

1. A retained close names a Claude or Antigravity model by digest, on a pool read as a subscription.
2. A placement decision looks up the model's rates for the close's evidence.
3. It then chooses the close's buckets. `buckets_for_model` needs the model's own name, and
   `resolved_model_slug` (`src/capacity/calibrate.rs:592`) looks the same rates up again to find it.
4. A lookup by digest hashes the catalogue's names one by one, so each such close with tokens costs
   two lookups per decision. With 4,096 of them a decision makes 8,194 lookups, two of those for the
   request's own model.

No grant, denial or amount depends on it. Models given as text, Codex models and budget pools do not
have the second lookup. The live listener passes no meter readings today, so it never reaches step 3.

The helper is older (`3bf433da`), but `ea326518` is the first commit that calls it for retained
closes.

## What the change that takes this up should do

- Resolve each distinct model once per decision, or keep the resolved name with the close.
- **Never choose the buckets from the rates the evidence step returns.** Without tokens those are
  `None`, even for a known model, so a Claude Opus close named by digest would lose its Opus bucket,
  and an Antigravity close would lose all of its buckets.
- Keep every answer the same.
