#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_worker_question_is_read_from_the_marker_onward() {
    assert_eq!(
        worker_question(Some("Did some work.\nUPSTROKE-QUESTION: opaque or signed?")).as_deref(),
        Some("opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "Did some work.\r\nUPSTROKE-QUESTION: opaque or signed?\r\n"
        ))
        .as_deref(),
        Some("opaque or signed?")
    );
    assert_eq!(
        worker_question(Some("UPSTROKE-QUESTION: which store?\nRedis or Postgres?")).as_deref(),
        Some("which store?\nRedis or Postgres?")
    );
    assert_eq!(
        worker_question(Some(
            "Did some work.\nUPSTROKE-QUESTION:\nShould cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("Should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "UPSTROKE-QUESTION:\r\n\r\nWhich store?\r\nRedis or Postgres?"
        ))
        .as_deref(),
        Some("Which store?\r\nRedis or Postgres?")
    );
    assert_eq!(worker_question(Some("UPSTROKE-QUESTION:   ")), None);
    assert_eq!(
        worker_question(Some("Did some work.\nUPSTROKE-QUESTION:\n   \n")),
        None
    );
    assert_eq!(worker_question(Some("no marker here")), None);
    assert_eq!(worker_question(None), None);
}

pub(super) fn run_inline_quoted_and_fenced_marker_mentions_do_not_trigger_a_question() {
    assert_eq!(
        worker_question(Some(
            "Updated section 28 citing `UPSTROKE-QUESTION:` handling at src/engine/attempt.rs:592."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "I will end with the UPSTROKE-QUESTION: marker if I get stuck."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Quoted prompt rule:\n> UPSTROKE-QUESTION: should cursors be opaque?"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Summary:\n- UPSTROKE-QUESTION: not a live question\n  UPSTROKE-QUESTION: indented example"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Documented protocol:\n```text\nUPSTROKE-QUESTION: should we proceed?\n```\nAll tests pass."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Documented protocol:\n```text\nUPSTROKE-QUESTION: should we proceed?\n```"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Documented protocol:\r\n```text\r\nUPSTROKE-QUESTION: should we proceed?\r\n```   \r\n"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Trailing text does not close:\n```text\nUPSTROKE-QUESTION: first\n``` not a closing fence\nUPSTROKE-QUESTION: second\n```\nDone."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Tilde block:\n~~~\nUPSTROKE-QUESTION: ignored inside tilde fence\n~~~\nDone."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Nested fence:\n````markdown\n```\nUPSTROKE-QUESTION: still inside 4-tick fence\n````\nDone."
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "What I ran:\n\n- ```sh\n  cargo test\n  ```\n\n```\nUPSTROKE-QUESTION: quoted example after list fence\n```"
        )),
        None
    );
    assert_eq!(
        worker_question(Some(
            "Inline ```UPSTROKE-QUESTION:``` mention.\nUPSTROKE-QUESTION: real question after inline ticks?"
        ))
        .as_deref(),
        Some("real question after inline ticks?")
    );
    assert_eq!(
        worker_question(Some(
            "```UPSTROKE-QUESTION:```\nUPSTROKE-QUESTION: real question after backtick-in-info line?"
        ))
        .as_deref(),
        Some("real question after backtick-in-info line?")
    );
}

pub(super) fn run_fences_in_lists_blockquotes_and_unclosed_blocks_do_not_hide_a_question() {
    assert_eq!(
        worker_question(Some(
            "What I ran:\n\n- ```sh\n  cargo test\n  ```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "What I ran:\n\n1. ```sh\n   cargo test\n   ```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "> ```sh\n> cargo test\n> ```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "Here is the output:\n```text\nerror[E0308]: mismatched types\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "````markdown\nsome code\n```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "```markdown\nRun:\n```sh\ncargo test\n```\n```\n\nUPSTROKE-QUESTION: should cursors be opaque or signed?"
        ))
        .as_deref(),
        Some("should cursors be opaque or signed?")
    );
    assert_eq!(
        worker_question(Some(
            "    ```text\nUPSTROKE-QUESTION: four-space indent is not a fence?"
        ))
        .as_deref(),
        Some("four-space indent is not a fence?")
    );
    assert_eq!(
        worker_question(Some(
            "UPSTROKE-QUESTION: option A or B?\n\n```text\nUPSTROKE-QUESTION: fenced example inside question\n```"
        ))
        .as_deref(),
        Some("option A or B?\n\n```text\nUPSTROKE-QUESTION: fenced example inside question\n```")
    );
}

pub(super) fn run_an_echoed_marker_does_not_swallow_the_real_question() {
    let reply = "The retry feedback says I can use the UPSTROKE-QUESTION: marker if I am \
                     blocked. I considered whether this needs one.\n\n\
                     UPSTROKE-QUESTION: should cursors be opaque or signed?";
    assert_eq!(
        worker_question(Some(reply)).as_deref(),
        Some("should cursors be opaque or signed?"),
        "last marker wins, matching the prompt and review.rs's verdict rule"
    );

    let two_markers = "UPSTROKE-QUESTION: earlier draft question?\n\n\
                       UPSTROKE-QUESTION: should cursors be opaque or signed?";
    assert_eq!(
        worker_question(Some(two_markers)).as_deref(),
        Some("should cursors be opaque or signed?"),
        "when two column-0 markers appear outside fences, the last marker wins"
    );
}

pub(super) fn run_an_outage_is_never_reclassified_as_a_question() {
    let quoting = "I will end with the UPSTROKE-QUESTION: marker if I get stuck.";
    let genuine = "Partial output.\nUPSTROKE-QUESTION: opaque or signed?";
    let output = crate::agent::ProcessOutput {
        stdout: String::new(),
        stderr: String::new(),
        code: Some(1),
        timed_out: false,
        output_limited: false,
        duration: Duration::ZERO,
    };
    for detail in [quoting, genuine] {
        for (status, expected) in [
            (OutcomeStatus::RateLimited, FailureKind::RateLimited),
            (OutcomeStatus::Timeout, FailureKind::Timeout),
            (OutcomeStatus::AgentError, FailureKind::AgentError),
        ] {
            let outcome = fake_outcome(status, Some(detail.to_owned()), "s0", None, Duration::ZERO);
            let failure = evaluate_outcome(&outcome, &output).expect("still a failure");
            assert_eq!(failure.kind, expected, "{status:?} must keep its own kind");
        }
    }

    let mut asked = fake_outcome(
        OutcomeStatus::Completed,
        Some("UPSTROKE-QUESTION: opaque or signed?".to_owned()),
        "s0",
        None,
        Duration::ZERO,
    );
    asked.diff = "diff --git a/x b/x\n+x\n".to_owned();
    assert_eq!(
        evaluate_outcome(&asked, &output).expect("parks").kind,
        FailureKind::NeedsHuman
    );
}

pub(super) fn run_a_rate_limited_failure_carries_a_limit_from_stderr_without_changing_its_reason() {
    const LIMIT: &str = "You've hit your 5-hour limit · resets 5:30am (UTC)\n";
    let output = |stderr: &str| crate::agent::ProcessOutput {
        stdout: CLAUDE_REQUEST_FAILED.to_owned(),
        stderr: stderr.to_owned(),
        code: Some(1),
        timed_out: false,
        output_limited: false,
        duration: Duration::ZERO,
    };

    let limited = output(LIMIT);
    let outcome = crate::agent::claude::ClaudeCodeAdapter
        .parse(&limited)
        .expect("parses");
    assert_eq!(outcome.status, OutcomeStatus::RateLimited);
    let failure = evaluate_outcome(&outcome, &limited).expect("a rate limit is a failure");
    assert_eq!(failure.kind, FailureKind::RateLimited);
    assert_eq!(failure.reason, "pool rate-limited: request failed");
    assert_eq!(failure.feedback, None);
    assert_eq!(failure.limit_message(), Some(LIMIT));

    let quiet = output("warning: telemetry disabled\n");
    let outcome = fake_outcome(
        OutcomeStatus::RateLimited,
        Some("5-hour limit reached".to_owned()),
        "s0",
        None,
        Duration::ZERO,
    );
    let failure = evaluate_outcome(&outcome, &quiet).expect("a rate limit is a failure");
    assert_eq!(failure.reason, "pool rate-limited: 5-hour limit reached");
    assert_eq!(
        failure.limit_message(),
        None,
        "stderr that did not signal the limit is not carried"
    );
}
