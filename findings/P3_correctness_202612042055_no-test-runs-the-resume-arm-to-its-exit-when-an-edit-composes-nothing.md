---
id: PR476-RESUME-ARM-FAILURE-EXIT-UNTESTED
severity: P3
disposition: deferred
category: correctness
pr: 476
reviewed_sha: 8392ffdddab9df5f6eb2fc8573ba16c938fde856
location: src/main.rs:463
provenance: pre_existing
first_bad:
guard: a test that runs upstroke resume with an edit file that composes no amendment through the command, asserting its failure exit and that nothing was appended
---

# No test runs the resume arm to its exit when an edit file composes nothing

## Failure sequence

1. `upstroke resume <run> --amend <file>` is handed an edit file the run cannot be asked about.
2. The offer's composition failed, so `Offer::apply_to` returns `Ok(false)`
   (`src/amend.rs:311-314`), and the resume arm returns `ExitCode::FAILURE` (`src/main.rs:463-464`).
3. No test reaches that branch through the command. The one test that executes the resume arm,
   `resume_with_an_unreadable_amend_file_fails_on_that_file` (`src/main.rs:1325`), fails at the
   edit file before the offer is composed; the engine test that follows an offer
   (`src/engine/tests.rs:27166-27179`) calls `amend::offer` and `apply_to` itself and asserts
   `Ok(true)`.
4. A change that let the arm go on after an offer that composed nothing would pass every test.

The #466 follow-up lane (#476) wrote it as the first of three notes that ruling r197's
continuation 1, section 7, sends to the next findings pull request
(`~/selfhost-rulings-20261113/r197-pr466-followup-approach/decision-c1.md:156-160`; the note
`~/selfhost-kit/evidence-unfiled/pr466-followup-c1-notes.md`). The note gives no grade and leaves
it to the findings pull request: filed here at P3, as a missing test with no wrong result
witnessed. The branch is older than #476: #476's base `a8f97aab` holds it.

From the command line, #466's lane saw the branch taken on its head `d9153fa1`:
`resume <run> --amend /dev/null` printed the refusal of the empty edit file, ending
`nothing was appended or dispatched`, and exited 1
(`~/selfhost-amend-writer-b-20261201/evidence/triage-2/cli/frontier-locks.out`, lines 12 to 17).
That run is a witness, not a test in the suite.

## On master

A search of master `d62550f1` for the `--amend` argument in tests finds the parse tests of
`src/main.rs`, the test named above, and the engine tests at `src/engine/tests.rs:27166` and
`:27354`, which call `amend::offer` directly.

## What the change that takes this up should do

Add a test that runs `upstroke resume` through the command with an edit file that composes no
amendment, asserting the failure exit and that nothing was appended to the run's log or dispatched.
