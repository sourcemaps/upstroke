---
id: W474-04
severity: P2
disposition: deferred
category: performance
pr: 474
reviewed_sha: 8e079cf92546417496fce01917ca63e31fb6f4e7
location: src/tracker/windows/claude.rs:90
provenance: introduced_by_feature
first_bad: 75c0ab48f414c33210a7199479e188424e82a5f7
guard: a judge test or benchmark reading one line whose object holds many distinct member names sharing a long prefix, showing that the judge's work grows no faster than the line's length, with the strict reading's refusals unchanged
---

## Failure sequence

The judge's strict visitor (`src/tracker/windows/claude.rs:90`) inserts every member of every object on a line into a serde_json Map, which with this build's features is a BTreeMap: objects on lines the judge later ignores, and model entries beyond the sixteen it keeps, included. For m distinct names that share a prefix as long as the suffixes that tell them apart, each insertion compares that prefix again at every level of the tree, so an object of B bytes can take work of the order of B log m byte comparisons, more than the line's length. The sixteen-model limit applies after this work, so it does not bound it. The frontier lens reported it as W474-04 (P2) and the regression lens as PR474-SUPERLINEAR-OBJECT-SCAN (P3), at pull request 474's reviewed commit: this file is the one record of both, at the higher severity. It is read from the code; no witness was run.

## What the change that takes this up should do

Make the judge's work on one line grow no faster than the line's length, whatever its objects' member names, and keep the strict reading's refusals as they are. Add the guard this file names. Then delete this file.
