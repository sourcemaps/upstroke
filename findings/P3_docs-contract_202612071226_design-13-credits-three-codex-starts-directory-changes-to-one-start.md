---
id: PR482-PREMISE-SNAPSHOT-INTERVAL
severity: P3
disposition: deferred
category: docs-contract
pr: 482
reviewed_sha: 82d79b56772678dabaf55bee74f077e91d18413f
location: design/13_design_capacity_engine.md:31
provenance: introduced_by_feature
first_bad: 3676a90b10c336635eb46c9f382c188099a05c31
guard: a documentation change to design/13_design_capacity_engine.md:31 and docs/internals/tracker/windows.md:400 that gives the interval the premise record measured
---

# Design 13 credits three Codex starts' directory changes to one start

## Failure sequence

Raised by #482's second pair's frontier lens at `82d79b56`, P3, by reading; no case was run. r218
merged #482 with it `deferred` and its record owed
(`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:6`), and passed
`no-file:PR482-PREMISE-SNAPSHOT-INTERVAL` (`:8`).

1. `design/13_design_capacity_engine.md:31` at `82d79b56` says: "Across one start (codex-cli
   0.172.0), with three other Codex app servers running on the box, files in Codex's plugin cache
   were added and removed, and `logs_2.sqlite` and its companions, `models_cache.json` and
   `tmp/arg0-linux` changed; that the start made these changes is inferred, not shown."
   `docs/internals/tracker/windows.md:400-404` says the same of "one Codex start recorded here".
   Both are the same at `455eb422`.
2. The premise script, `~/selfhost-capacity-codex-20261204/premise-check.py` (SHA-256
   `413f22242b3ad9a8b60acbf423f06e2085e1433572b6731c1678eaae8e559eb6`), takes `snap0` (line 238),
   runs three starts, P1a (line 239), P1b (line 242) and P2 (line 243), with a wait of 30 seconds
   after the first (line 241), takes `snap1` (line 245), and records the difference as
   `codex_dir_changed` (lines 246-248).
3. Its report, `~/selfhost-capacity-codex-20261204/evidence/premise-check-r209/report.json` (SHA-256
   `4c2b207296b1f6e6a6a2cad5d5b31b6d0e4b94546901ad488281dd91cdfdfe7b`, as that directory's
   `SHA256SUMS` lists it), ran from 21:07:17Z to 21:07:48Z on 2026-12-04, and each start exited 0.
   Its `codex_dir_changed` lists 160 paths added, all in the plugin cache; 164 removed, 160 in the
   plugin cache and four under `tmp/arg0-linux`; and five modified: `logs_2.sqlite`,
   `logs_2.sqlite-shm`, `logs_2.sqlite-wal`, `models_cache.json` and one plugin install file. The
   `summary.md` beside it (SHA-256
   `e74b781a207f3d21cf5aa1e4d84cde35dbc979963fefd4a85f49e9ce1596d9a9`) gives its starts, line 6, as
   "3 of r209's six".
4. r215's fourth start, `~/selfhost-capacity-codex-20261204/evidence/premise-start-r215/report.json`
   (SHA-256 `8f34416f7bac58c09f6d2feb371718b6a806d7abc763b6a5f5848fec5b4c920b`), records
   `auth_before`, `auth_after` and `auth_changed` (false), and holds no `codex_dir_changed`.
5. So the changes the sentence gives were measured over three starts, not one.

The frontier lens's finding,
`~/selfhost-capacity-codex-20261204/pr3b/evidence/review-frontier-82d79b5.md` (SHA-256
`d02ce97385966bbe46b789d7c59e7cfa461f4568d0f6335bb94d66bba703939a`), line 57:

> The script snapshots the directory -> P1a, P1b and P2 run before the next snapshot -> the repair
> assigns the aggregate observations to a single-start interval the script never measured.

The lane driver's triage records the same reading
(`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-table.md`, row G4). `first_bad` is
`3676a90b` (r1-design-13), the commit that wrote "Across one start" into the design, found with
`git log -S`; the notes' sentence came in `2d779e80` (r1-notes), found the same way.

## What the change that takes this up should do

Change `design/13_design_capacity_engine.md:31` and `docs/internals/tracker/windows.md:400` to give
the interval the record measured: three starts, P1a, P1b and P2 (codex-cli 0.172.0), between one
snapshot and the next. Keep the sentence that the starts' making these changes is inferred, not
shown. No code change.
