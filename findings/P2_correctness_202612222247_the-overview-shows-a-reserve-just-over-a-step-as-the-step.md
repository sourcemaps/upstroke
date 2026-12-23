---
id: PR800-RESERVE-ROUNDING
severity: P2
disposition: deferred
category: correctness
pr: 800
reviewed_sha: 9b69f23c5b757772acc66e627d072d78ce4c6897
location: src/overview/allowance.rs:620
provenance: introduced_by_feature
first_bad: 0affd66b2b1c211cb8c6a7dbdfea73507fd2c6c8
guard: the second overview pull request must repair it, before any command shows the overview
---

## Failure sequence

The overview can show one percent less than the reserve or safety margin that is set, and one
percent more than a saved reading leaves after that reserve.

    a pool with `reserve = 0.2000000000005` and `safety_margin = 0.1500000000005`
    -> `kept_basis_points` (src/overview/allowance.rs:617) takes the fixed tolerance of 1e-12 off
       before it rounds up, and gets 2,000 and 1,500 basis points instead of 2,001 and 1,501
    -> the overview says 20% and 15%, and rounding up gives 21% and 16%
    -> a saved window that is 30% used then leaves 50% after the reserve, and 49% is right

**It happens only next to a step.** The setting has to lie less than a millionth of a millionth of
the pool over a whole hundredth of a percent. Design section 29 states this precision.

**No command is hit yet.** Nothing outside the tests calls the overview.

**Taking the tolerance away is worse.** Plain settings such as 0.07, 0.14, 0.28 and 0.56 would show
8%, 15%, 29% and 57%, because each of them times 10,000 comes out a little over the whole number.

These two tests fail when they are added at the end of the tests in `src/overview/allowance.rs`:

```rust
#[test]
fn a_reserve_and_a_margin_a_hair_over_a_whole_percent_are_rounded_up() {
    let tree = scratch("a-hair-over");
    let more = shares("0.2000000000005", "0.1500000000005");
    let options = options_with(tree.path(), &table("home", "codex", WINDOW, &more));
    assert_eq!(shares_of(&pools_of(&taken(&options))[0]), (21, 16));
}

#[test]
fn a_reserve_a_hair_over_20_percent_leaves_49_percent_of_a_window_30_percent_used() {
    let tree = scratch("a-hair-over-with-a-reading");
    let more = shares("0.2000000000005", "0.15");
    let options = options_with(tree.path(), &table("home", "claude-code", WINDOW, &more));
    let windows = vec![json_window("five_hour", None, 30.0, SOON)];
    let entry = entry_at("home", "claude-code", "default", FRESH, windows);
    let file = tree.path().join("windows.json");
    let left = pools_of(&taken(&saved_to(&options, &file, vec![entry])))[0].left;
    let percent = Percent::rounded_down(4_900);
    assert_eq!(left, Left::AtMost { percent });
}
```

## What the change that takes this up should do

- Make both tests above pass.
- Keep 0.07, 0.14, 0.28 and 0.56 at 7%, 14%, 28% and 56%, with a test.
- A reserve and a margin are settings, and nothing is calculated before they are shown. So round up
  from the setting's own decimal digits, the shortest ones that read back as the same number, and
  use no tolerance.
- Take the reserve and the margin out of the sentence on precision in design section 29.
