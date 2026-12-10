---
id: PR502-CURL-COMPACT-MATCHES-WRONG-FIELD
severity: P3
disposition: deferred
category: correctness
pr: 502
reviewed_sha: b4958a2c8c88885feb7aaa756c552b2b5ea1c853
location: src/tracker/transport.rs:474-476
provenance: fix_regression
first_bad: 4ae533bc
guard: On the repaired head every `alias` and `overlap` case in both pair-2 scripts must exit 101. The `normal` case, both forced renames and all 100 moving-directory runs must still pass.
---

# The compact curl check can match another field

P3, test-only. The regression lens reported this same defect as
PR502-CURL-COMPACT-MASKS-OTHER-FIELDS; this file is the one record for both, under the frontier
lens's id. Every source line cited below is at #502's reviewed head `b4958a2c`; the cited lines of
`src/tracker/transport.rs` read the same in master's tree at the merge `a1a224e5`.

## Failure sequence

1. `tracker::transport::tests::command_payload_debug_hides_recorded_curl_input`
   (`src/tracker/transport.rs:387-489`) sends one request through a `Scripted` runner and renders
   the recorded `RunnerRequest` compact (`{ran:?}`) and pretty (`{ran:#?}`). For each layout it
   builds a workspace needle, compact `workspace: {:?}` (`:464`) and pretty
   `\n    workspace: {:#?},\n` (`:465`), splits the rendering once at the needle's first occurrence
   (`:474-476`), and asserts that the secret and its packed decimal bytes are absent from both
   halves (`:477-487`).
2. The pretty needle starts with a line feed and the field's indentation, so it matches only a
   whole top-level field. The compact needle has no left boundary: `split_once` takes the first
   `workspace: "<path>"` text, wherever it starts. So the split can land in another field whose
   name ends with `workspace` and whose value is the same path, such as `previous_workspace` or
   `fallback_workspace`: a marker in that path is then in neither half, even when the real
   `workspace` field hides its value. A field whose name is a marker's start followed by
   `workspace`, such as `synth-curl-secret-zq4workspace`, puts the marker's last character inside
   the matched text, so a marker that spans the split is in neither half either.
3. Master `3fbb71c7`, the control, asserted that the recorded workspace equals the probe workspace
   and that the secret is absent from the whole layout. It failed every renamed-directory case at
   that equality and the stationary overlap at the secret check. The repair `4ae533bc` dropped the
   equality to end the rename red and moved the secret checks onto the two halves, which lost the
   overlap's detection (`~/selfhost-rulings-20261113/r270-pr502-merge-decision/decision.md:53`).

## Witnesses

Every marker in these observations is synthetic test input: the test's own `synth-curl-secret-zq4w`,
its comma-joined decimal bytes, and probe directories renamed to those strings. The alias and
overlap cases pass only under a hand-written `RunnerRequest` formatter, which a witness patch puts
in place of the derived `Debug` (`src/runner/contract.rs:146`). These observations describe a gap
in the test's check and claim no credential exposure; r270 records that the unmutated head shows
no marker in either rendering (r270's `decision.md:6`).

Frontier ran `python3 pr502-field.py`. The command, script and patches are in
`~/selfhost-debug-guards-20261210/evidence/review-b4958a2/frontier/witness/PR502-CURL-COMPACT-MATCHES-WRONG-FIELD/`.
Its contract patch adds a `previous_workspace` field holding a second path before or after the real
`workspace` (`before`, `after`), or shows `workspace` as `"<hidden>"` followed by that field
(`alias`); its transport patch renames the probe directory to the secret or its decimal spelling,
which is also that second path. The script runs 16 cases: two spellings, two layouts, and `normal`,
`before`, `after` and `alias`. On the reviewed head (`field-head.log`) both compact `alias` cases
passed with exit 0 (`:7`, `:15`), both pretty aliases failed with exit 101 at the missing-field
`expect` (`:11`, `:19`), the four `normal` cases passed, and all eight `before` and `after` cases
failed with 101 at the outside-the-field assertions. On the master control `3fbb71c7`
(`field-master.log:65-80`) the old workspace equality rejected all 16, every one a forced rename.

Regression ran `bash pr502-workspace-field.sh`. The command, script and patches are in
`~/selfhost-debug-guards-20261210/evidence/review-b4958a2/regression/witness/PR502-CURL-COMPACT-MASKS-OTHER-FIELDS/`.
Its contract patch shows, in the compact layout, `workspace` as `"<hidden>"` followed by
`fallback_workspace` holding the path (`alias`), or a field named `synth-curl-secret-zq4workspace`
holding the path before the real `workspace` (`overlap`); it can also add a `copy` field holding
the path in one layout (`copy-compact`, `copy-pretty`). Its transport patch renames the probe
directory to the secret or its decimal spelling, as the frontier's does. On the reviewed head
(`field-regression-head.log`) the stationary overlap, with no rename, passed with exit 0 (`:4`),
both renamed-directory aliases passed (`:5-6`), and all four copy controls failed with 101
(`:7-10`). Earlier master rejected the stationary overlap at its whole-layout secret check
(`field-regression-master.log:4`) and the six rename cases at workspace equality (`:5-10`).

The lane's driver replayed both scripts on each revision; the four runs ended between 16:32:23Z and
16:34:10Z on 2026-12-10 (`~/selfhost-debug-guards-20261210/evidence/progress.md:104-107`). The four
logs are in `~/selfhost-debug-guards-20261210/evidence/pair2-driver-replays/`, whose `SHA256SUMS`
lists these hashes:

| Log | SHA-256 |
| --- | --- |
| `field-head.log` | `c9a4065846173eebc2999df888ae03f39a088c2ffdda311f7f2b28b96ca3b3de` |
| `field-master.log` | `f4c2065ab448777e32b350c6944c41f2e99cb9382831424798da6fe353c9fde9` |
| `field-regression-head.log` | `d4edb084b009857b2b274503b4ba28cfc74e196e4e422515c64f1363a3584938` |
| `field-regression-master.log` | `2d73984c3f18b163a163573d05672cc56a6fd1cf635cd9ad36cf4dd66ad8e5d0` |

## Raised by

Pair 2 read #502 at `b4958a2c`, and both lenses returned CHANGES_REQUIRED. The frontier lens
reported PR502-CURL-COMPACT-MATCHES-WRONG-FIELD at `src/tracker/transport.rs:475`, and the
regression lens reported PR502-CURL-COMPACT-MASKS-OTHER-FIELDS at `:474`, the same defect
reproduced without a rename (`~/selfhost-debug-guards-20261210/evidence/triage-pair2.md:7-8`).
The three review comments:

- Frontier text: https://github.com/sourcemaps/upstroke/pull/502#issuecomment-7592943696
- Frontier JSON: https://github.com/sourcemaps/upstroke/pull/502#issuecomment-7592946034
- Regression: https://github.com/sourcemaps/upstroke/pull/502#issuecomment-7592948170

Ruling r270 merged #502 at `b4958a2c` with the two ids deferred as one witnessed test-only P3
(`~/selfhost-rulings-20261113/r270-pr502-merge-decision/decision.md:6`). Its step 5 has the next
findings pull request file one record under the frontier lens's id, naming the regression lens's
id as the same defect (`:46`). Its step 1 note is
`~/selfhost-kit/evidence-unfiled/pr502-curl-compact-matches-wrong-field-20261210.md` (SHA-256
`94b9398e5536aacc693df3ec8c11a80975a39bbee1020ed28fc88767fb9d571b` at creation, the lane's
`evidence/progress.md:120`). #502 merged at `a1a224e5` (`:139`). This file records the defect open
and makes no repair.

first_bad is `4ae533bc` ("upstroke: t1-marker attempt 1"), the repair commit in #502 that added the
split; r270 names it as the commit that introduced the defect (`decision.md:6`).

## What the change that takes this up should do

Make the compact exemption identify the complete top-level `workspace` field and cover only its
rendered path. On the repaired head every `alias` and `overlap` case in both pair-2 scripts must
exit 101. The `normal` case, both forced renames and all 100 moving-directory runs must still pass.
