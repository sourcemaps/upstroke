---
id: CW-13
severity: P3
disposition: deferred
category: docs-contract
pr: 475
reviewed_sha: a3bc646f888928edc2b3c1a6234beb5ec5b2908e
location: src/main.rs:72
provenance: introduced_by_feature
first_bad: faaaa24f31468ee581b5f812d3ba824472d60add
guard: the capacity command's help test asserts the scoped sentence, and design 18's capacity section says the same
---

## Failure sequence

The `--refresh` help (`src/main.rs:72`) and design 18's capacity section (`design/18_design_cli_surface.md:84`) say that `--refresh` and `--windows` are the only flags of any command that cause a network request, and that `run` and `resume` never do. They count the request made by the Claude Code that `--windows` starts, and under that count `run` and `resume` do cause network requests: each agent a run or a resumed task starts is a vendor CLI that makes its own. Master's sentence, "Only this flag reaches a network; run and resume never do", counted upstroke's own requests only. The review pair of pull request 475 reported it at the reviewed commit, the frontier lens as CW-13 and the regression lens as PR475-NETWORK-HELP: this file is the one record of both. Read, not run.

## What the change that takes this up should do

Scope the help and design 18's sentence to the requests they mean: the billing and usage requests upstroke makes with `--refresh`, and the usage request made by the Claude Code that `--windows` starts, leaving the engine's own boundary to design 4. Add the guard this file names. Then delete this file.
