---
id: PR475-RECORDER-SCOPED-OWNERSHIP
severity: P3
disposition: deferred
category: performance
pr: 475
reviewed_sha: a20541431c68d6b7bc7d5d45a8d41c4754d82508
location: src/tracker/windows.rs:987
provenance: introduced_by_feature
first_bad: 68379c7ac2b6e467fcf16121533b7d796ea95d9d
guard: the reader's test runner borrows its request log and clock, and the helper moves the finished log into its result
---

## Failure sequence

The window reader's test helper allocates its request log as `Arc<Mutex<Vec<_>>>` and its clock as `Arc<AtomicU64>`, hands the recording runner clones of both, and, once the reader has dropped the runner, clones the log out of the one owner left. The runner does not outlive the call, so the sharing stands in for an ownership decision, which the ownership standard's `MUST` forbids: shared ownership is for a real multi-owner lifecycle. Test code only. Pull request 475's review reported it at the reviewed commit.

## What the change that takes this up should do

Make the recording runner borrow the log and the clock from the helper's frame, and move the finished log into the helper's result; the tests that read the requests stay as they are. Then delete this file.
