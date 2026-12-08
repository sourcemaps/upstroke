---
id: W474-07
severity: P3
disposition: deferred
category: correctness
pr: 474
reviewed_sha: 8e079cf92546417496fce01917ca63e31fb6f4e7
location: src/tracker/windows.rs:178
provenance: introduced_by_feature
first_bad: 4e401d5691a13c1b0c4a251add1f6b53472f44aa
guard: a document test asserting that the renderer's error is the window module's own type, naming the failed step, with serde_json's error kept as its source
---

## Failure sequence

The public renderer returns serde_json's error to its caller unchanged: its `to_string_pretty(&printed)?` (`src/tracker/windows.rs:178`) carries a raw `serde_json::Error` across the module's boundary, which the errors standard (`standards/07_standards_errors_and_panics.md`) names as a finding. The plan that built the module prescribed that signature, so the public error contract and the standard need to be reconciled, not only the line changed. The frontier review of pull request 474 reported it at the reviewed commit; it is read from the code, and no witness was run.

## What the change that takes this up should do

Give the renderer an error of the window module's own that names the step that failed and keeps serde_json's error as its source, or record in the standard why this boundary may carry serde_json's error; either way, the module's notes say the same as the code. Add the guard this file names. Then delete this file.
