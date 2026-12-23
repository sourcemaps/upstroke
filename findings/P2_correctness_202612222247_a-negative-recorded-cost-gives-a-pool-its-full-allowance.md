---
id: PR800-NEGATIVE-SPEND
severity: P2
disposition: deferred
category: correctness
pr: 800
reviewed_sha: 9b69f23c5b757772acc66e627d072d78ce4c6897
location: src/capacity.rs:395
provenance: pre_existing
first_bad: 35558b22b573d0caef342423ec71aa69403361fc
guard: the second overview pull request must repair it, before any command shows the overview
---

## Failure sequence

A recorded cost below zero makes a pool look as if nothing had been spent.

    a run's log holds an `attempt_finished` with `cost_usd: -1`; the Claude adapter copies the cost
    out of the CLI's answer without a check (src/agent/claude/output.rs:36)
    -> `Spend::add` adds it to the pool's total (src/capacity.rs:395)
    -> against an allowance of $100 the share left is 1.01 (src/capacity.rs:727)
    -> `effective_remaining` clamps that to 1, all of the pool
    -> with no reserve and no safety margin the overview says "at most 100% left", from this
       month's recorded spend, although the only cost recorded is not a usable one

The estimate that `upstroke capacity` prints has the same fault, and had it before the overview was
added. The export format refuses a negative cost (src/export/format.rs:164), and the pooled view
leaves one out (src/capacity.rs:1034).

**No command shows it through the overview yet.** Nothing outside the tests calls the overview. No
answer of the CLI kept in the tests holds a negative cost.

This test fails when it is added at the end of the tests in `src/overview/allowance.rs`:

```rust
#[test]
fn a_recorded_cost_below_zero_does_not_give_the_full_allowance() {
    let tree = scratch("a-cost-below-zero");
    run_log(tree.path(), vec![spent("api", -1.0)]);
    let more = format!("monthly_allowance = 100\n{}", shares("0.0", "0.0"));
    let options = options_with(tree.path(), &table("api", "codex", "api-key", &more));
    let left = pools_of(&taken(&options))[0].left;
    let percent = Percent::rounded_down(10_000);
    assert_ne!(left, Left::AtMost { percent });
}
```

## What the change that takes this up should do

- Make the test above pass. When a pool's recorded spend is below zero, show a reading that counts
  if there is one, and `unknown` otherwise.
- Leave what a total of zero or more shows as it is.
- The overview sees only the total, so a negative cost inside a positive total stays hidden from it.
  Only a check where the cost is recorded or added, in the adapter or in `Spend::add`, finds that
  one. If the change does not make that check, keep a record of what is left.
