#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn parses_a_fenced_verdict() {
    let text = "```json\n{\"pass\": true, \"reasons\": [\"meets the criteria\"], \
                \"required_changes\": []}\n```\n";
    let verdict = parse_verdict(text).expect("verdict");
    assert!(verdict.pass);
    assert_eq!(verdict.reasons, ["meets the criteria"]);
    assert!(verdict.required_changes.is_empty());
}

#[test]
fn prose_and_an_example_before_a_filled_pass_are_not_authoritative() {
    let text = "I will answer in this shape:\n```json\n{\"pass\": true, \"reasons\": \
                [\"example\"]}\n```\nAfter reading the diff:\n```json\n{\"pass\": false, \
                \"reasons\": [\"no tests\"], \"required_changes\": [\"add a round-trip \
                test\"]}\n```\n";
    assert!(
        parse_verdict(text).is_none(),
        "multiple candidate blocks have no unambiguous authority"
    );
}

#[test]
fn plain_fences_and_bare_json_are_not_authoritative() {
    let plain = "```\n{\"pass\": false}\n```";
    assert!(parse_verdict(plain).is_none());

    let bare = "Verdict: {\"pass\": true, \"reasons\": \"single string\"}";
    assert!(parse_verdict(bare).is_none());
}

#[test]
fn authoritative_envelope_accepts_crlf_and_optional_lists() {
    let verdict =
        parse_verdict("```json\r\n{\"pass\": true, \"reasons\": \"single string\"}\r\n```")
            .expect("one exact Windows-formatted verdict envelope");
    assert!(verdict.pass);
    assert_eq!(verdict.reasons, ["single string"]);
    assert!(verdict.required_changes.is_empty());
}

#[test]
fn a_mangled_final_verdict_never_falls_back_to_an_earlier_pass() {
    for botched in [
        r#"{"pass": "false", "reasons": ["no tests"]}"#,
        r#"{"pass": false, "reasons": ["no tests"],}"#,
        r#"{"verdict": {"pass": false}}"#,
    ] {
        let text = format!(
            "I will answer in this shape:\n```json\n{{\"pass\": true, \"reasons\": \
             [\"example\"]}}\n```\nHaving read the diff:\n```json\n{botched}\n```\n"
        );
        assert!(
            parse_verdict(&text).is_none(),
            "must not resurrect the earlier pass for: {botched}"
        );
    }
}

#[test]
fn unclosed_final_verdict_never_falls_back_to_an_earlier_pass() {
    let text = "I will answer in this shape:\n```json\n{\"pass\": true, \"reasons\": \
                [\"example\"]}\n```\nHaving read the diff:\n```json\n{\"pass\": false, \
                \"reasons\": [\"no tests\"]\n```\n";
    assert!(
        parse_verdict(text).is_none(),
        "an incomplete final rejection must not resurrect the earlier pass"
    );
}

#[test]
fn a_refusal_quoting_the_template_is_not_a_pass() {
    let text = "I was unable to complete this review: the diff appears truncated. For \
                reference the required shape is {\"pass\": true, \"reasons\": [\"why you \
                reached this verdict\"]} but I cannot fill it in honestly.";
    let echoed_schema = "the shape is {\"pass\": <true or false>, \"reasons\": [<why>]}";
    assert!(
        parse_verdict(echoed_schema).is_none(),
        "the prompt's schema must not itself parse as a verdict"
    );
    assert!(
        parse_verdict(text).is_none(),
        "a refusal cannot approve merely by quoting an invented filled example"
    );
}

#[test]
fn quoted_fences_and_prose_do_not_create_an_authoritative_verdict() {
    let text = "Citing the change:\n```diff\n@@ -1,3 +1,3 @@\n ```bash\n-old\n+new\n \
                ```\n```\nThat breaks the block.\n```json\n{\"pass\": false, \"reasons\": \
                [\"README fence broken\"], \"required_changes\": [\"restore the fence\"]}\n\
                ```\n";
    assert!(parse_verdict(text).is_none());
}

#[test]
fn trailing_prose_inside_the_fence_is_not_authoritative() {
    let text = "```json\n{\"pass\": false, \"reasons\": [\"no tests\"]}\nNote: please add \
                coverage.\n```";
    assert!(parse_verdict(text).is_none());
}

#[test]
fn prose_before_a_filled_pass_object_is_not_an_authoritative_verdict() {
    let text = "The required answer would be:\n```json\n{\"pass\": true, \"reasons\": \
                [\"example only\"], \"required_changes\": []}\n```";
    assert!(
        parse_verdict(text).is_none(),
        "a filled example surrounded by prose cannot approve"
    );
}

#[test]
fn needs_human_is_read_only_from_a_literal_true() {
    let asked = parse_verdict(
        "```json\n{\"pass\": false, \"reasons\": [\"the acceptance criteria contradict the \
         API contract\"], \"needs_human\": true}\n```",
    )
    .expect("verdict");
    assert!(asked.needs_human);
    assert!(!asked.pass);

    for silent in [
        "```json\n{\"pass\": false, \"reasons\": [\"no tests\"]}\n```",
        "```json\n{\"pass\": false, \"needs_human\": false}\n```",
        "```json\n{\"pass\": false, \"needs_human\": \"yes\"}\n```",
        "```json\n{\"pass\": true, \"needs_human\": null}\n```",
    ] {
        assert!(
            !parse_verdict(silent).expect("verdict").needs_human,
            "must not escalate on: {silent}"
        );
    }
}

#[test]
fn the_prompt_teaches_needs_human_without_offering_it_as_an_escape_hatch() {
    let task = task();
    let cx = ReviewCx {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: profile_for("claude-code", "claude-opus-5", "review", Effort::High),
        lens: Lens::Acceptance,
        task: ReviewSubject::of(&task),
        diff: "+++ b/src/api.rs\n+fn encode() {}\n",
        artifacts: &[],
        decisions: &[],
        workspace: Path::new("."),
        settings_dir: Path::new("."),
        reviews_dir: Path::new("."),
        stem: "00-t1-1".to_owned(),
        timeout: Duration::from_secs(60),
        spent: None,
    };
    let prompt = materialize_prompt(&cx).expect("prompt");
    assert!(prompt.contains("\"needs_human\""), "in the schema");
    assert!(prompt.contains("not an escape hatch"));
    assert!(
        prompt.contains("being unsure is a fail"),
        "uncertainty is a verdict, not an escalation"
    );
    assert!(
        parse_verdict(&prompt).is_none(),
        "the prompt's own schema must never parse as a verdict"
    );
}

#[test]
fn the_operators_answer_reaches_the_judge_as_a_decision() {
    let task = task();
    let decisions = ["Render bare bytes when the value is not an exact multiple.".to_owned()];
    let cx = ReviewCx {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: profile_for("claude-code", "claude-opus-5", "review", Effort::High),
        lens: Lens::Acceptance,
        task: ReviewSubject::of(&task),
        diff: "+++ b/src/api.rs\n+fn encode() {}\n",
        artifacts: &[],
        decisions: &decisions,
        workspace: Path::new("."),
        settings_dir: Path::new("."),
        reviews_dir: Path::new("."),
        stem: "00-t1-1".to_owned(),
        timeout: Duration::from_secs(60),
        spent: None,
    };
    let prompt = materialize_prompt(&cx).expect("prompt");
    assert!(
        prompt.contains(&decisions[0]),
        "the answer itself: {prompt}"
    );
    assert!(
        prompt.contains("decision from a person"),
        "framed as instruction, not as agent-authored data: {prompt}"
    );
    assert!(prompt.contains("re-litigate"), "{prompt}");

    let mut bare = cx;
    bare.decisions = &[];
    let plain = materialize_prompt(&bare).expect("prompt");
    assert!(!plain.contains("decision from a person"), "{plain}");
}

#[test]
fn rejects_prose_and_shapeless_json() {
    assert!(parse_verdict("This looks good to me, ship it.").is_none());
    assert!(parse_verdict("```json\n{\"verdict\": \"good\"}\n```").is_none());
    assert!(parse_verdict("```json\n{\"pass\": \"yes\"}\n```").is_none());
    assert!(parse_verdict("").is_none());
}

#[test]
fn prompt_shows_the_diff_and_demands_the_shape() {
    let task = task();
    let artifacts = [("conventions-brief".to_owned(), "Use snake_case.".to_owned())];
    let cx = ReviewCx {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: profile_for("claude-code", "claude-opus-5", "review", Effort::High),
        lens: Lens::Acceptance,
        task: ReviewSubject::of(&task),
        diff: "+++ b/src/api.rs\n+fn encode() {}\n",
        artifacts: &artifacts,
        decisions: &[],
        workspace: Path::new("."),
        settings_dir: Path::new("."),
        reviews_dir: Path::new("."),
        stem: "00-t1".to_owned(),
        timeout: Duration::from_secs(60),
        spent: None,
    };
    let prompt = materialize_prompt(&cx).expect("prompt");
    assert!(prompt.contains("READ-ONLY"));
    assert!(prompt.contains("find reasons this change should NOT be accepted"));
    assert!(prompt.contains("Cursors round-trip"), "acceptance included");
    assert!(prompt.contains("+fn encode() {}"), "diff included");
    assert!(prompt.contains("Use snake_case."), "artifacts included");
    assert!(prompt.contains("```json"), "verdict shape demanded");
    assert!(
        !prompt.contains("Implement opaque cursor encode/decode.\n\nThe change"),
        "task body present but not conflated with the diff section"
    );
}

#[test]
fn broad_diffs_keep_every_file_in_the_review_prompt() {
    let filler = "+let unchanged_context = 1;\n".repeat(2_500);
    let broad = format!(
        "diff --git a/first.rs b/first.rs\n+++ b/first.rs\n+FIRST_FILE_MARKER\n\
         {filler}\
         diff --git a/last.rs b/last.rs\n+++ b/last.rs\n+LAST_FILE_MARKER\n"
    );
    assert!(broad.len() > 60 * 1024, "exercise the old defect");
    assert!(broad.len() < MAX_DIFF_BYTES);
    let task = task();
    let cx = ReviewCx {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: profile_for("claude-code", "claude-opus-5", "review", Effort::High),
        lens: Lens::Acceptance,
        task: ReviewSubject::of(&task),
        diff: &broad,
        artifacts: &[],
        decisions: &[],
        workspace: Path::new("."),
        settings_dir: Path::new("."),
        reviews_dir: Path::new("."),
        stem: "00-t1-1".to_owned(),
        timeout: Duration::from_secs(60),
        spent: None,
    };
    let prompt = materialize_prompt(&cx).expect("prompt");
    assert!(prompt.contains("FIRST_FILE_MARKER"));
    assert!(prompt.contains("LAST_FILE_MARKER"));
    assert!(!prompt.contains("was cut"));
}

#[test]
fn quoted_fences_in_the_diff_cannot_close_the_block() {
    let task = task();
    let diff = "diff --git a/README.md b/README.md\n+++ b/README.md\n \
                ```rust\n+fn added() {}\n ```\n";
    let cx = ReviewCx {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: profile_for("claude-code", "claude-opus-5", "review", Effort::High),
        lens: Lens::Acceptance,
        task: ReviewSubject::of(&task),
        diff,
        artifacts: &[("brief".to_owned(), "Use ``` for code.".to_owned())],
        decisions: &[],
        workspace: Path::new("."),
        settings_dir: Path::new("."),
        reviews_dir: Path::new("."),
        stem: "00-t1-1".to_owned(),
        timeout: Duration::from_secs(60),
        spent: None,
    };
    let prompt = materialize_prompt(&cx).expect("prompt");
    assert!(prompt.contains("````diff"), "fence escalated: {prompt}");
    assert!(prompt.contains("DATA UNDER REVIEW"), "framed as untrusted");
}

#[test]
fn the_second_opinion_prompt_is_independent_and_says_so() {
    let task = task();
    let cx = ReviewCx {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: profile_for(
            "copilot",
            "gpt-5.3-codex",
            "second-opinion-gpt-5.3-codex",
            Effort::High,
        ),
        lens: Lens::SecondOpinion,
        task: ReviewSubject::of(&task),
        diff: "+++ b/src/api.rs\n+fn encode() {}\n",
        artifacts: &[],
        decisions: &[],
        workspace: Path::new("."),
        settings_dir: Path::new("."),
        reviews_dir: Path::new("."),
        stem: "00-t1-1".to_owned(),
        timeout: Duration::from_secs(60),
        spent: None,
    };
    let prompt = materialize_prompt(&cx).expect("prompt");
    assert!(prompt.contains("two independent reviewers"));
    assert!(
        prompt.contains("not told its verdict"),
        "a reviewer told the other approved stops looking"
    );
    assert!(prompt.contains("find reasons this change should NOT be accepted"));
    assert!(prompt.contains("DATA UNDER REVIEW"));
    assert!(
        parse_verdict(&prompt).is_none(),
        "the prompt's own schema must never parse as a verdict"
    );

    let mut plain = cx;
    plain.lens = Lens::Acceptance;
    let baseline = materialize_prompt(&plain).expect("prompt");
    assert!(!baseline.contains("two independent reviewers"));
    assert!(baseline.starts_with("You are reviewing one task's changes"));
}
