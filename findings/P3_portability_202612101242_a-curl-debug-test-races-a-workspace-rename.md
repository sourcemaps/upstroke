---
id: PR499-CURL-DEBUG-TEST-RACES-WORKSPACE-RENAME
severity: P3
disposition: deferred
category: portability
pr: 499
reviewed_sha: ea21fe698959e1cf54b364b3ac086e5860c19a2d
location: src/tracker/transport.rs:430
provenance: fix_regression
first_bad: e38e9773b6dc51a45ed940d12f257b17a1ce080a
guard: the change that checks the secret of tracker::transport::tests::command_payload_debug_hides_recorded_curl_input against the recorded request's workspace and removes the workspace equality comparison; the pr499_moving_cwd witness must then pass all 100 moving runs, and the directory and hexadecimal-tail witnesses must still hold
---

# A curl Debug test races a workspace rename

## Failure sequence

1. The test `tracker::transport::tests::command_payload_debug_hides_recorded_curl_input` probes the
   workspace first and picks its synthetic secret against that probe's `Debug` rendering. It then
   sends a request through the curl transport, whose scripted runner records the actual request.
2. A directory can be renamed between the fixture's workspace probe and recording the actual
   request. The test then asserts that the recorded workspace equals the probed one
   (`src/tracker/transport.rs:430`), and after such a rename that comparison fails.
3. The stationary transport suite passed. Under renames, only
   `command_payload_debug_hides_recorded_curl_input` failed, at its workspace equality comparison.

## What the change that takes this up should do

Check the secret against the recorded request's workspace, and remove the workspace equality
comparison. The `pr499_moving_cwd` witness must then pass all 100 moving runs, and both the
directory and hexadecimal-tail witnesses must still hold.
