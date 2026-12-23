---
id: PR800-ESTIMATE-ROUNDING
severity: P2
disposition: deferred
category: correctness
pr: 800
reviewed_sha: 9b69f23c5b757772acc66e627d072d78ce4c6897
location: src/overview/allowance.rs:629
provenance: introduced_by_feature
first_bad: 0affd66b2b1c211cb8c6a7dbdfea73507fd2c6c8
guard: the second overview pull request must repair it, before any command shows the overview
---

## Failure sequence

The overview can show one percent more than a pool really has left.

    a pool with `monthly_allowance = 128`, no reserve and no safety margin
    -> $64.0000000001 of recorded spend leaves a share just under a half, 0.49999999999921875
    -> `left_basis_points` (src/overview/allowance.rs:626) adds the fixed tolerance of 1e-12 before
       it rounds down, and gets 5,000 basis points instead of 4,999
    -> the overview says "at most 50% left", and rounding down gives 49%

**It happens only next to a step.** The share has to lie less than a millionth of a millionth of
the pool under a whole hundredth of a percent. Design section 29 states this precision.

**No command is hit yet.** Nothing outside the tests calls the overview.

**Taking the tolerance away is worse.** A pool with the default reserve and margin and no spend
would show 64% instead of 65%, and 570 costs of $0.10 against an allowance of $100 would show 42%
instead of 43%, because the arithmetic itself lands a little under those steps.

This test fails when it is added at the end of the tests in `src/overview/allowance.rs`:

```rust
#[test]
fn a_share_a_little_under_a_half_is_shown_as_49_percent() {
    let tree = scratch("just-under-a-half");
    run_log(tree.path(), vec![spent("api", 64.000_000_000_1)]);
    let more = format!("monthly_allowance = 128\n{}", shares("0.0", "0.0"));
    let options = options_with(tree.path(), &table("api", "codex", "api-key", &more));
    let left = pools_of(&taken(&options))[0].left;
    let percent = Percent::rounded_down(4_900);
    assert_eq!(left, Left::AtMost { percent });
}
```

## What the change that takes this up should do

- Make the test above pass.
- Keep the two figures above at 65% and 43%, each with a test.
- Use a tolerance no larger than the error this calculation can make. Each recorded cost that is
  added, and each of the few steps after the sum, moves the share by at most 2^-53 of the pool, so
  `(10 + attempts) * 2^-53` is enough.
- Say in design section 29 what remains. The exact value is lost in the sum, so $64.00000000000002
  of $128 can still show 50%.
