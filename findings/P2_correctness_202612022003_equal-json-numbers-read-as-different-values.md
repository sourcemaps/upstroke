---
id: W474-01
severity: P2
disposition: deferred
category: correctness
pr: 474
reviewed_sha: 8e079cf92546417496fce01917ca63e31fb6f4e7
location: src/tracker/windows/claude.rs:107
provenance: introduced_by_feature
first_bad: 75c0ab48f414c33210a7199479e188424e82a5f7
guard: a judge test giving one window's percentage in two spellings of the same number, 99.00006103515625 and 99.000061035156250, asserting that both read and print as 99.00006103515625; and one giving a member the judge does not read the value 1.797693134862315700e308, asserting that the answer is still read
---

## Failure sequence

The judge decodes each line of the CLI's answer with serde_json's default number parsing (`src/tracker/windows/claude.rs:107`), which is a best-effort parse unless serde_json's float_roundtrip feature is on, so a number can lose its exact value before the judge stores it. A window's `utilization` of 99.00006103515625, which is exactly 99 + 2⁻¹⁴, is read and printed as 99.00006103515624; the same number written with one more trailing zero reads and prints as 99.00006103515625. In a member the judge does not read, 1.7976931348623157e308 passes, while 1.797693134862315700e308 and the integer expansion of f64::MAX, both the same number, make the whole answer `CliAnswerUnrecognised`. The frontier review of pull request 474 reported it at the reviewed commit, and the operator's triage reproduced it there with the reviewer's two witness tests, both failing.

## What the change that takes this up should do

Read every number in the answer to the value its decimal text names, so that two spellings of one number give one reading: for example with serde_json's float_roundtrip feature, or by reading the number's own text. Add the guard this file names. Then delete this file.
