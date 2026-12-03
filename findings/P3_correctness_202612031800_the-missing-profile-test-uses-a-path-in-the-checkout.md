---
id: PR475-MISSING-PROFILE-FIXTURE-USES-CHECKOUT
severity: P3
disposition: deferred
category: correctness
pr: 475
reviewed_sha: a20541431c68d6b7bc7d5d45a8d41c4754d82508
location: src/tracker/windows.rs:1251
provenance: introduced_by_feature
first_bad: 68379c7ac2b6e467fcf16121533b7d796ea95d9d
guard: the missing profile is a child of a scratch tree the test owns, and the test passes with a file of that name at the checkout's root
---

## Failure sequence

The test `a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked` names its missing profile `no-such-profile` under the checkout's root and expects `profile-missing`. An untracked file of that name at the root makes the reader answer `profile-not-a-directory`, rightly, and the test fails: the product is right and the fixture is not. Test code only. Pull request 475's review reported it at the reviewed commit, and the operator reproduced it there: with the file, the module's tests read 30 passed and 1 failed.

## What the change that takes this up should do

Make the missing path a child of a scratch tree the test owns, so that no file in the checkout can stand at it. Then delete this file.
