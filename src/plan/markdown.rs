//! Extended notes: `docs/internals/plan/markdown.md`

mod annotation;
mod assemble;
mod drafts;
mod hints;
mod sections;

use std::borrow::Cow;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::{Parsed, PlanAdapter};
use crate::error::UpstrokeError;
use crate::ir::{Plan, PlanSource, content_hash};
use crate::ir::{TaskKind, Tier};

use annotation::ReadAs;
use assemble::{assemble, collect_artifacts};
use drafts::{Draft, checklist_drafts, section_draft};
use hints::push_unique;
use sections::split_sections;

pub const ADAPTER_ID: &str = "markdown";

pub struct MarkdownPlanAdapter;

impl PlanAdapter for MarkdownPlanAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }

    fn sniff(&self, raw: &str) -> bool {
        let source = parser_source(raw);
        source.lines().any(|l| {
            let t = l.trim_start();
            t.starts_with('#') || t.starts_with("- [") || is_ordered_item(t)
        })
    }

    fn parse_with_warnings(&self, raw: &str) -> Result<Parsed, UpstrokeError> {
        let mut warnings = Vec::new();
        let sections = split_sections(raw, &mut warnings);
        let drafts: Vec<Draft> = if sections.is_empty() {
            checklist_drafts(raw, &mut warnings)
        } else {
            sections
                .iter()
                .map(|s| section_draft(raw, s, ReadAs::Plan, &mut warnings))
                .collect()
        };
        if drafts.is_empty() {
            return Err(UpstrokeError::Parse {
                message: "no tasks found: expected `##`/`###` sections, a top-level checklist, \
                          or numbered steps"
                    .to_owned(),
            }
            .with_warnings(warnings));
        }
        let mut tasks = assemble(drafts);
        let artifacts = collect_artifacts(&mut tasks, &mut warnings);
        Ok(Parsed {
            plan: Plan {
                source: PlanSource {
                    adapter: ADAPTER_ID.to_owned(),
                    hash: content_hash(raw.as_bytes()),
                },
                tasks,
                artifacts,
            },
            warnings,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenAttributes {
    pub id: Option<String>,
    pub kind: Option<TaskKind>,
    pub depends: Option<Vec<String>>,
    pub tier: Option<Tier>,
    pub min: Option<Tier>,
    pub needs: Option<Vec<String>>,
    pub out: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSection {
    pub title: String,
    pub body: String,
    pub acceptance: Vec<String>,
    pub path_hints: Vec<String>,
    pub written: WrittenAttributes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditFile {
    pub sections: Vec<EditSection>,
    pub warnings: Vec<String>,
}

pub fn parse_edit_file(raw: &str) -> EditFile {
    let mut warnings = Vec::new();
    let mut edits = Vec::new();
    for section in split_sections(raw, &mut warnings) {
        let Draft {
            title,
            body,
            acceptance,
            hints,
            annotation,
        } = section_draft(raw, &section, ReadAs::Edit, &mut warnings);
        let mut path_hints = annotation.paths;
        for hint in &hints {
            push_unique(&mut path_hints, hint);
        }
        edits.push(EditSection {
            title,
            body,
            acceptance,
            path_hints,
            written: WrittenAttributes {
                id: annotation.id,
                kind: annotation.kind,
                depends: annotation.depends,
                tier: annotation.tier,
                min: annotation.min,
                needs: annotation.needs,
                out: annotation.out,
            },
        });
    }
    EditFile {
        sections: edits,
        warnings,
    }
}

pub fn preamble(raw: &str) -> &str {
    let sections = split_sections(raw, &mut Vec::new());
    match sections.first() {
        Some(first) => raw
            .get(..first.heading_start)
            .map_or(raw, |above| above.trim_end_matches(' ')),
        None => raw,
    }
}

pub fn checklist_lines(raw: &str) -> Vec<usize> {
    let source = parser_source(raw);
    let mut counter = LineCounter::new(&source);
    let mut lines = Vec::new();
    for (event, range) in Parser::new_ext(&source, md_options()).into_offset_iter() {
        if let Event::TaskListMarker(_) = event {
            lines.push(counter.line_at(range.start));
        }
    }
    lines
}

pub fn text_item_lines(raw: &str) -> Vec<usize> {
    let source = parser_source(raw);
    let mut counter = LineCounter::new(&source);
    let mut open = Vec::new();
    let mut listed: usize = 0;
    let mut lines = Vec::new();
    for (event, range) in Parser::new_ext(&source, md_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Item) => open.push(counter.line_at(range.start)),
            Event::End(TagEnd::Item) => {
                open.pop();
                listed = listed.min(open.len());
            }
            Event::Text(text) | Event::Code(text) if !text.trim().is_empty() => {
                for line in open.iter().skip(listed) {
                    if lines.last() != Some(line) {
                        lines.push(*line);
                    }
                }
                listed = open.len();
            }
            _ => {}
        }
    }
    lines
}

struct LineCounter<'a> {
    bytes: std::str::Bytes<'a>,
    reached: usize,
    line: usize,
}

impl<'a> LineCounter<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            bytes: source.bytes(),
            reached: 0,
            line: 1,
        }
    }

    fn line_at(&mut self, offset: usize) -> usize {
        if let Some(step) = offset.checked_sub(self.reached) {
            let walked = self.bytes.by_ref().take(step);
            self.line += walked.filter(|byte| *byte == b'\n').count();
            self.reached = offset;
        }
        self.line
    }
}

fn md_options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TASKLISTS);
    options
}

fn parser_source(raw: &str) -> Cow<'_, str> {
    let has_lone_cr = raw.ends_with('\r')
        || raw
            .as_bytes()
            .windows(2)
            .any(|pair| matches!(pair, [b'\r', next] if *next != b'\n'));
    if !has_lone_cr {
        return Cow::Borrowed(raw);
    }
    let mut normalized = String::with_capacity(raw.len());
    let mut characters = raw.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\r' && characters.peek() != Some(&'\n') {
            normalized.push('\n');
        } else {
            normalized.push(character);
        }
    }
    Cow::Owned(normalized)
}

fn is_ordered_item(line: &str) -> bool {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let rest = &line[digits..];
    digits > 0 && (rest.starts_with(". ") || rest.starts_with(") "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ArtifactId, TaskId, TaskKind, Tier};
    use crate::plan::corpus;

    fn parse(raw: &str) -> Parsed {
        MarkdownPlanAdapter
            .parse_with_warnings(raw)
            .expect("plan should parse")
    }

    #[test]
    fn annotated_sample_fixture_parses_fully() {
        let parsed = parse(corpus::SAMPLE_PLAN);
        let tasks = &parsed.plan.tasks;
        assert_eq!(tasks.len(), 4);

        let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["api-design", "cursors", "fix-obo", "docs"]);

        let api = &tasks[0];
        assert_eq!(api.kind, TaskKind::Design);
        assert!(
            api.depends_on.is_empty(),
            "depends= breaks the default chain"
        );
        assert_eq!(api.suggested_tier, Some(Tier::Frontier));
        assert_eq!(api.artifacts_out, [ArtifactId::from("api-contract")]);
        assert_eq!(api.acceptance.len(), 2);
        assert!(api.acceptance[0].contains("Cursor format"));
        assert!(api.body.contains("Define cursor format"));
        assert!(
            !api.body.contains("upstroke:"),
            "annotation stripped from body"
        );

        let cursors = &tasks[1];
        assert_eq!(cursors.depends_on, [TaskId::from("api-design")]);
        assert_eq!(cursors.artifacts_in, [ArtifactId::from("api-contract")]);
        assert!(cursors.path_hints.iter().any(|p| p == "src/api/**"));

        let fix = &tasks[2];
        assert_eq!(fix.kind, TaskKind::Fix);
        assert_eq!(fix.min_tier, Some(Tier::Mid));

        assert_eq!(parsed.plan.artifacts.len(), 1);
        assert_eq!(
            parsed.plan.artifacts[0].produced_by,
            Some(TaskId::from("api-design"))
        );
        assert!(
            parsed.warnings.is_empty(),
            "no warnings expected: {:?}",
            parsed.warnings
        );
    }

    #[test]
    fn bare_fixture_uses_heuristics() {
        let parsed = parse(corpus::BARE_PLAN);
        let tasks = &parsed.plan.tasks;
        assert_eq!(tasks.len(), 5);

        let kinds: Vec<TaskKind> = tasks.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                TaskKind::Design,
                TaskKind::Implement,
                TaskKind::Fix,
                TaskKind::Test,
                TaskKind::Docs,
            ]
        );

        assert!(tasks[0].depends_on.is_empty());
        for pair in tasks.windows(2) {
            assert_eq!(pair[1].depends_on, [pair[0].id.clone()]);
        }

        assert_eq!(parsed.plan.artifacts.len(), 1);
        assert_eq!(
            parsed.plan.artifacts[0].id,
            ArtifactId::from("conventions-brief")
        );
    }

    #[test]
    fn unknown_attribute_warns_but_still_parses() {
        let parsed = parse("## Fix the thing\n<!-- upstroke: id=fix-1 wibble=frob -->\n");
        assert_eq!(parsed.plan.tasks[0].id, TaskId::from("fix-1"));
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.contains("unknown annotation attribute `wibble`")),
            "warnings: {:?}",
            parsed.warnings
        );
    }

    #[test]
    fn a_no_tasks_refusal_keeps_the_orphan_annotation_warning() {
        let error = MarkdownPlanAdapter
            .parse_with_warnings("# Plan\n<!-- upstroke: id=orphan -->\n\n- plain bullet\n")
            .expect_err("plain bullets do not become tasks");
        let rendered = error.to_string();
        assert!(rendered.contains("no tasks found"), "{rendered}");
        assert!(
            rendered.contains("outside any checklist item"),
            "{rendered}"
        );
        assert!(matches!(error, UpstrokeError::WithWarnings(_)));
    }

    #[test]
    fn an_unclosed_heading_annotation_warns_without_rewriting_the_title() {
        let parsed = parse("## Title <!-- upstroke: id=a\nkind=fix -->\nBody.\n");
        let task = &parsed.plan.tasks[0];
        assert_eq!(task.title, "Title <!-- upstroke: id=a");
        assert_eq!(task.kind, TaskKind::Implement);
        assert!(task.body.contains("kind=fix -->"));
        assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
        assert!(parsed.warnings[0].contains("unterminated upstroke annotation in heading"));
        assert!(parsed.warnings[0].contains("title is unchanged"));
    }

    #[test]
    fn code_escaped_and_author_comment_examples_in_headings_are_not_annotations() {
        for raw in [
            "## Title `<!-- upstroke: id=a`\nBody.\n",
            "## Title \\<!-- upstroke: id=a\nBody.\n",
            "## Title &lt;!-- upstroke: id=a\nBody.\n",
            "## Title <!-- note <!-- upstroke: id=a\nBody.\n",
            "## Title <!-- note -->\nBody.\n",
        ] {
            let parsed = parse(raw);
            assert!(parsed.warnings.is_empty(), "{raw:?}: {:?}", parsed.warnings);
        }
    }

    #[test]
    fn lone_cr_parser_normalization_preserves_offsets_bodies_and_the_original_input_hash() {
        for raw in ["plain\ntext", "plain\r\ntext", "", "é\r\n"] {
            assert!(matches!(parser_source(raw), Cow::Borrowed(_)), "{raw:?}");
        }
        let raw = "é\rβ\r\nγ\r";
        let normalized = parser_source(raw);
        assert_eq!(normalized, "é\nβ\r\nγ\n");
        assert_eq!(normalized.len(), raw.len());

        let raw = "## First\r<!-- upstroke: id=a -->\ré\rβ\r\r## Second\rBody.\r";
        let parsed = parse(raw);
        assert_eq!(parsed.plan.tasks.len(), 2);
        assert_eq!(parsed.plan.tasks[0].body, "é\rβ");
        assert_eq!(parsed.plan.tasks[1].body, "Body.");
        assert_eq!(parsed.plan.source.hash, content_hash(raw.as_bytes()));
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    }

    #[test]
    fn malformed_attribute_and_bad_values_warn() {
        let parsed = parse("## Task one\n<!-- upstroke: standalone tier=galactic kind=wat -->\n");
        let joined = parsed.warnings.join("\n");
        assert!(joined.contains("malformed annotation attribute `standalone`"));
        assert!(joined.contains("unknown tier `galactic`"));
        assert!(joined.contains("unknown kind `wat`"));
        assert_eq!(parsed.plan.tasks[0].suggested_tier, None);
    }

    #[test]
    fn empty_depends_is_explicit_none_and_absent_is_document_order() {
        let raw = "## First\n\n## Second\n<!-- upstroke: depends= -->\n\n## Third\n";
        let tasks = parse(raw).plan.tasks;
        assert!(tasks[0].depends_on.is_empty());
        assert!(
            tasks[1].depends_on.is_empty(),
            "depends= must break the chain"
        );
        assert_eq!(tasks[2].depends_on, [tasks[1].id.clone()]);
    }

    #[test]
    fn derived_ids_are_slugged_and_uniquified() {
        let raw = "## Fix the parser\n\n## Fix the parser\n\n## Fix the parser!\n";
        let tasks = parse(raw).plan.tasks;
        let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["fix-the-parser", "fix-the-parser-2", "fix-the-parser-3"]
        );
    }

    #[test]
    fn an_explicit_id_is_reserved_before_an_earlier_draft_derives_a_colliding_slug() {
        let raw = "## Fix X\n\n## Second\n<!-- upstroke: id=fix-x -->\n";
        let tasks = parse(raw).plan.tasks;
        let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["fix-x-2", "fix-x"],
            "the later draft's explicit id must win `fix-x`; the earlier, \
             untitled-in-annotation draft derives around it"
        );
    }

    #[test]
    fn checklist_plans_become_tasks() {
        let raw = "\
# Checklist plan

- [ ] Design the widget API <!-- upstroke: id=widget-api tier=frontier -->
- [x] Implement the widget store
- [ ] Test widget rendering
";
        let parsed = parse(raw);
        let tasks = &parsed.plan.tasks;
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].id, TaskId::from("widget-api"));
        assert_eq!(tasks[0].suggested_tier, Some(Tier::Frontier));
        assert_eq!(tasks[1].kind, TaskKind::Implement);
        assert_eq!(tasks[2].kind, TaskKind::Test);
        assert_eq!(tasks[2].depends_on, [tasks[1].id.clone()]);
        assert!(
            !tasks[0].title.contains("upstroke"),
            "annotation not in title"
        );
    }

    #[test]
    fn ordered_step_plans_become_tasks() {
        let parsed = parse(corpus::STEPS_PLAN);
        let tasks = &parsed.plan.tasks;
        assert_eq!(tasks.len(), 4);
        let kinds: Vec<TaskKind> = tasks.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                TaskKind::Design,
                TaskKind::Implement,
                TaskKind::Fix,
                TaskKind::Docs,
            ]
        );
        assert_eq!(tasks[1].depends_on, [tasks[0].id.clone()]);
        assert!(
            tasks[1]
                .path_hints
                .iter()
                .any(|h| h == "src/limit/bucket.rs"),
            "nested bullet feeds hints: {:?}",
            tasks[1].path_hints
        );
    }

    #[test]
    fn plain_unordered_bullets_are_not_tasks() {
        let raw = "# Notes\n\n- just a thought\n- another thought\n";
        let err = MarkdownPlanAdapter
            .parse_with_warnings(raw)
            .expect_err("prose bullets must not become tasks");
        assert!(err.to_string().contains("no tasks found"));
    }

    #[test]
    fn plan_without_tasks_errors() {
        let err = MarkdownPlanAdapter
            .parse_with_warnings("just prose, no structure\n")
            .expect_err("should fail");
        assert!(err.to_string().contains("no tasks found"));
    }

    #[test]
    fn needs_without_producer_warns() {
        let parsed = parse("## Build it\n<!-- upstroke: needs=ghost-contract -->\n");
        assert!(parsed.warnings.iter().any(|w| w.contains("ghost-contract")));
    }

    #[test]
    fn path_hints_collected_from_body_and_annotation() {
        let parsed = parse(
            "## Implement cursor codec\n<!-- upstroke: paths=src/api/** -->\nTouch `src/api/cursor.rs` and src/api/mod.rs while at it.\n",
        );
        let hints = &parsed.plan.tasks[0].path_hints;
        assert_eq!(hints[0], "src/api/**", "annotation paths come first");
        assert!(hints.iter().any(|h| h == "src/api/cursor.rs"));
        assert!(hints.iter().any(|h| h == "src/api/mod.rs"));
    }

    #[test]
    fn nested_acceptance_items_keep_the_parent_criterion() {
        let parsed = parse(
            "## Task\n\nAcceptance:\n- Cursor format documented\n  - covers the base64 form\n- Errors covered\n",
        );
        assert_eq!(
            parsed.plan.tasks[0].acceptance,
            [
                "Cursor format documented",
                "covers the base64 form",
                "Errors covered"
            ],
            "parent and child criteria both survive, in document order"
        );
    }

    #[test]
    fn acceptance_heading_forms_arm_without_becoming_tasks() {
        let parsed = parse(
            "## Implement search\n\nBuild it.\n\n### Acceptance\n- Field list agreed\n\n## Next task\n",
        );
        let tasks = &parsed.plan.tasks;
        assert_eq!(tasks.len(), 2, "`### Acceptance` is not a task: {tasks:?}");
        assert_eq!(tasks[0].acceptance, ["Field list agreed"]);
        assert_eq!(tasks[1].title, "Next task");

        let parsed = parse("## Task\n\n#### Done when\n- it works\n");
        assert_eq!(parsed.plan.tasks[0].acceptance, ["it works"]);
    }

    #[test]
    fn an_invisible_comment_does_not_disarm_acceptance() {
        let parsed = parse(
            "## Task\n<!-- upstroke: id=t1 -->\n\nAcceptance:\n\n<!-- note -->\n\n- still collected\n",
        );
        assert_eq!(parsed.plan.tasks[0].acceptance, ["still collected"]);
    }

    #[test]
    fn headings_inside_containers_are_not_tasks() {
        let raw = "## Review notes\n\n> ## Original proposal\n> keep cursors opaque\n\nOur take.\n";
        let parsed = parse(raw);
        let tasks = &parsed.plan.tasks;
        assert_eq!(
            tasks.len(),
            1,
            "quoted heading must not spawn a task: {tasks:?}"
        );
        assert_eq!(tasks[0].title, "Review notes");
        assert!(
            tasks[0].body.contains("Our take"),
            "body survives past the quote"
        );
    }

    #[test]
    fn multi_line_annotations_are_parsed() {
        let parsed = parse(
            "## Design the API\n<!-- upstroke: id=api-design kind=design\n     depends= tier=frontier -->\nBody text.\n",
        );
        let task = &parsed.plan.tasks[0];
        assert_eq!(task.id, TaskId::from("api-design"));
        assert_eq!(task.kind, TaskKind::Design);
        assert_eq!(task.suggested_tier, Some(Tier::Frontier));
        assert!(task.depends_on.is_empty(), "depends= honored across lines");
        assert!(
            !task.body.contains("upstroke:"),
            "annotation stripped: {}",
            task.body
        );
        assert!(
            parsed.warnings.is_empty(),
            "warnings: {:?}",
            parsed.warnings
        );
    }

    #[test]
    fn inline_heading_annotations_are_parsed() {
        let parsed = parse("## Fix the parser <!-- upstroke: id=fix-1 depends= -->\nBody.\n");
        let task = &parsed.plan.tasks[0];
        assert_eq!(task.id, TaskId::from("fix-1"));
        assert!(task.depends_on.is_empty());
        assert!(!task.title.contains("upstroke"), "title: {}", task.title);
    }

    #[test]
    fn wrapped_checklist_titles_keep_word_spacing() {
        let raw =
            "# Plan\n\n1. Implement the token-bucket\n   middleware for the API\n2. Ship it\n";
        let parsed = parse(raw);
        assert_eq!(
            parsed.plan.tasks[0].title,
            "Implement the token-bucket middleware for the API"
        );
        assert_eq!(
            parsed.plan.tasks[0].id,
            TaskId::from("implement-the-token-bucket-middleware-for-the-api")
        );
    }

    #[test]
    fn crlf_plans_parse_identically() {
        let lf = corpus::SAMPLE_PLAN.replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        let from_lf = MarkdownPlanAdapter
            .parse_with_warnings(&lf)
            .expect("lf parses");
        let from_crlf = MarkdownPlanAdapter
            .parse_with_warnings(&crlf)
            .expect("crlf parses");
        assert_eq!(from_lf.plan.source.hash, from_crlf.plan.source.hash);
        let ids =
            |p: &Parsed| -> Vec<String> { p.plan.tasks.iter().map(|t| t.id.to_string()).collect() };
        assert_eq!(ids(&from_lf), ids(&from_crlf));
        assert_eq!(
            from_lf.plan.tasks[0].acceptance,
            from_crlf.plan.tasks[0].acceptance
        );
    }

    #[test]
    fn sniff_accepts_markdown_shapes() {
        assert!(MarkdownPlanAdapter.sniff("# Title\n"));
        assert!(MarkdownPlanAdapter.sniff("- [ ] item\n"));
        assert!(!MarkdownPlanAdapter.sniff("{\"tasks\": []}"));
    }

    #[test]
    fn an_edit_file_reads_each_section_as_the_plan_reader_reads_it() {
        let hinted = "## Rework the codec\n<!-- upstroke: paths=src/api/cursor.rs -->\nTouch `src/api/codec.rs` and src/api/mod.rs; src/api/cursor.rs stays as it is.\n";
        for raw in [corpus::SAMPLE_PLAN, corpus::BARE_PLAN, hinted] {
            let tasks = parse(raw).plan.tasks;
            let edit = parse_edit_file(raw);
            assert_eq!(edit.sections.len(), tasks.len(), "{raw:?}");
            for (section, task) in edit.sections.iter().zip(&tasks) {
                assert_eq!(section.title, task.title, "{raw:?}");
                assert_eq!(section.body, task.body, "{raw:?}");
                assert_eq!(section.acceptance, task.acceptance, "{raw:?}");
                assert_eq!(section.path_hints, task.path_hints, "{raw:?}");
            }
        }
        assert_eq!(
            parse_edit_file(hinted).sections[0].path_hints,
            ["src/api/cursor.rs", "src/api/codec.rs", "src/api/mod.rs"]
        );
    }

    #[test]
    fn an_edit_file_defaults_nothing() {
        let raw = "## Design the codec\n\nSketch it.\n\n## Fix the codec\n\nRepair it.\n";
        let tasks = parse(raw).plan.tasks;
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].id, TaskId::from("design-the-codec"));
        assert_eq!(tasks[0].kind, TaskKind::Design);
        assert_eq!(
            tasks[0].artifacts_out,
            [ArtifactId::from("conventions-brief")]
        );
        assert_eq!(tasks[1].id, TaskId::from("fix-the-codec"));
        assert_eq!(tasks[1].kind, TaskKind::Fix);
        assert_eq!(tasks[1].depends_on, [tasks[0].id.clone()]);
        let unwritten = WrittenAttributes {
            id: None,
            kind: None,
            depends: None,
            tier: None,
            min: None,
            needs: None,
            out: None,
        };
        let edit = parse_edit_file(raw);
        assert_eq!(edit.sections.len(), 2);
        for section in &edit.sections {
            assert_eq!(section.written, unwritten, "{}", section.title);
        }

        let raw = "## Rework the codec\n<!-- upstroke: id=codec kind=refactor depends=api,store tier=frontier min=mid needs=contract out=notes paths=src/codec/**,src/api.rs -->\nTouch `src/codec/mod.rs`.\n";
        let edit = parse_edit_file(raw);
        assert!(edit.warnings.is_empty(), "{:?}", edit.warnings);
        assert_eq!(edit.sections.len(), 1);
        let section = &edit.sections[0];
        assert_eq!(
            section.written,
            WrittenAttributes {
                id: Some("codec".to_owned()),
                kind: Some(TaskKind::Refactor),
                depends: Some(vec!["api".to_owned(), "store".to_owned()]),
                tier: Some(Tier::Frontier),
                min: Some(Tier::Mid),
                needs: Some(vec!["contract".to_owned()]),
                out: Some(vec!["notes".to_owned()]),
            }
        );
        assert_eq!(
            section.path_hints,
            ["src/codec/**", "src/api.rs", "src/codec/mod.rs"]
        );
    }

    #[test]
    fn a_written_empty_needs_or_out_is_kept_apart_from_an_absent_one() {
        let empty: Option<Vec<String>> = Some(Vec::new());
        for (written, needs, out) in [
            ("needs=", empty.clone(), None),
            ("out=", None, empty.clone()),
            ("needs= out=", empty.clone(), empty.clone()),
            ("", None, None),
        ] {
            let raw =
                format!("## Rework the codec\n<!-- upstroke: id=codec {written} -->\nTouch it.\n");
            let edit = parse_edit_file(&raw);
            assert!(edit.warnings.is_empty(), "{raw:?}: {:?}", edit.warnings);
            assert_eq!(edit.sections.len(), 1, "{raw:?}");
            let section = &edit.sections[0];
            assert_eq!(section.written.needs, needs, "{raw:?}");
            assert_eq!(section.written.out, out, "{raw:?}");
        }
    }

    #[test]
    fn a_plan_writing_needs_or_out_empty_reads_as_one_writing_neither() {
        let plan = |written: &str| {
            parse(&format!(
                "## Sketch the codec\n<!-- upstroke: id=sketch kind=design{written} -->\nSketch it.\n\n## Build the codec\n<!-- upstroke: id=build -->\nBuild it.\n"
            ))
        };
        let neither = plan("");
        let empty = plan(" needs= out=");
        assert_eq!(neither.plan.tasks.len(), 2);
        assert_eq!(empty.plan.tasks.len(), 2);
        for (from_empty, from_neither) in empty.plan.tasks.iter().zip(&neither.plan.tasks) {
            assert_eq!(from_empty.id, from_neither.id);
            assert_eq!(from_empty.artifacts_in, from_neither.artifacts_in);
            assert_eq!(from_empty.artifacts_out, from_neither.artifacts_out);
        }
        assert_eq!(
            serde_json::to_value(&empty.plan.tasks).expect("tasks serialize"),
            serde_json::to_value(&neither.plan.tasks).expect("tasks serialize")
        );
        assert_eq!(neither.plan.tasks[0].kind, TaskKind::Design);
        assert!(neither.plan.tasks[0].artifacts_in.is_empty());
        assert_eq!(
            neither.plan.tasks[0].artifacts_out,
            [ArtifactId::from("conventions-brief")]
        );
        assert!(neither.plan.tasks[1].artifacts_in.is_empty());
        assert!(neither.plan.tasks[1].artifacts_out.is_empty());
        assert_eq!(empty.warnings, neither.warnings);
    }

    #[test]
    fn an_edit_file_reports_what_the_plan_reader_warns_of() {
        for (raw, warned) in [
            (
                "## Task\n<!-- upstroke: id=a wibble=frob -->\n",
                "unknown annotation attribute `wibble`",
            ),
            (
                "## Task\n<!-- upstroke: id=a standalone -->\n",
                "malformed annotation attribute `standalone`",
            ),
            (
                "## Task\n<!-- upstroke: id=a id=b -->\n",
                "annotation attribute `id` repeated",
            ),
            (
                "## Task\n<!-- upstroke: id=a -->\n<!-- upstroke: id=b -->\n",
                "multiple upstroke annotations in section `Task`",
            ),
            (
                "## Task\n<!-- upstroke: id=a kind=fix\nBody.\n",
                "unterminated upstroke annotation in section `Task`",
            ),
        ] {
            let edit = parse_edit_file(raw);
            assert!(!edit.warnings.is_empty(), "{raw:?}");
            assert!(
                edit.warnings.iter().any(|w| w.contains(warned)),
                "{raw:?}: {:?}",
                edit.warnings
            );
            assert_eq!(edit.warnings, parse(raw).warnings, "{raw:?}");
        }

        let checklist = "- [ ] Design the widget\n- [ ] Build the widget\n";
        let edit = parse_edit_file(checklist);
        assert!(edit.sections.is_empty(), "{:?}", edit.sections);
        assert!(edit.warnings.is_empty(), "{:?}", edit.warnings);
        assert_eq!(parse(checklist).plan.tasks.len(), 2);
    }

    #[test]
    fn a_refused_value_is_warned_of_in_the_terms_of_the_file_read() {
        for (raw, as_plan, as_edit) in [
            (
                "## Task\n<!-- upstroke: id= -->\n",
                "empty id in section `Task`; the id is derived from the title",
                "empty id in section `Task`; an edit derives no id from the title",
            ),
            (
                "## Task\n<!-- upstroke: id=a kind=wat -->\n",
                "unknown kind `wat` in section `Task`; falling back to heuristics",
                "unknown kind `wat` in section `Task`; an edit changes only title, body, acceptance and path hints",
            ),
            (
                "## Task\n<!-- upstroke: id=a tier=wat -->\n",
                "unknown tier `wat` in section `Task`; ignored, routing chooses the tier",
                "unknown tier `wat` in section `Task`; an edit changes only title, body, acceptance and path hints",
            ),
            (
                "## Task\n<!-- upstroke: id=a min=wat -->\n",
                "unknown min tier `wat` in section `Task`; ignored, so no floor binds and the task may run at any tier",
                "unknown min tier `wat` in section `Task`; an edit changes only title, body, acceptance and path hints",
            ),
        ] {
            assert_eq!(parse(raw).warnings, [as_plan], "{raw:?}");
            assert_eq!(parse_edit_file(raw).warnings, [as_edit], "{raw:?}");
        }

        let checklist = "- [ ] Design the widget\n  <!-- upstroke: id= -->\n";
        assert_eq!(
            parse(checklist).warnings,
            ["empty id in checklist item; the id is derived from the title"]
        );
    }

    #[test]
    fn the_preamble_ends_where_the_first_section_begins_as_the_reader_finds_it() {
        for (raw, above) in [
            (
                "# T\n\nAssumptions: none\n\n## A\nbody\n",
                "# T\n\nAssumptions: none\n\n",
            ),
            (
                "Assumptions: none\n\n   ## A\nbody\n",
                "Assumptions: none\n\n",
            ),
            (
                "Assumptions: none\n\n```\n## x\n```\n\n## A\nbody\n",
                "Assumptions: none\n\n```\n## x\n```\n\n",
            ),
            (
                "Assumptions: none\n\n> ## x\n\n## A\nbody\n",
                "Assumptions: none\n\n> ## x\n\n",
            ),
            (
                "# T\n\n## Acceptance\n- x\n\n## A\nbody\n",
                "# T\n\n## Acceptance\n- x\n\n",
            ),
            (
                "# T\n\nAssumptions: none\n\n- [ ] a\n",
                "# T\n\nAssumptions: none\n\n- [ ] a\n",
            ),
        ] {
            assert_eq!(preamble(raw), above, "{raw:?}");
        }
    }

    #[test]
    fn checklist_lines_are_the_items_the_readers_parser_marks() {
        let raw = "\
- [ ] a
* [x] b
1. [ ] c
- plain
  - [X] d

> - [ ] e

```
- [ ] f
```

    - [ ] g

- [y] h
";
        assert_eq!(checklist_lines(raw), [1, 2, 3, 5, 7]);
    }

    #[test]
    fn text_item_lines_are_the_list_items_the_readers_parser_finds_with_text_in_them() {
        for raw in [
            "- a\n",
            "- `code`\n",
            "- - nested\n",
            "1. numbered\n",
            "> - quoted\n",
        ] {
            assert_eq!(text_item_lines(raw), [1], "{raw:?}");
        }
        for raw in [
            "- - -\n",
            "- * * *\n",
            "- [topic]: /notes\n",
            "- <!-- note -->\n",
            "```\n- x\n```\n",
        ] {
            let lines = text_item_lines(raw);
            assert!(lines.is_empty(), "{raw:?}: {lines:?}");
        }

        let raw = "\
Intro.

- a
- `code`

Between.

- - -

- * * *

- [topic]: /notes

- <!-- note -->

```
- x
```

1. numbered

> - quoted

- - nested
- * * *
  - deep

End.
";
        assert_eq!(text_item_lines(raw), [3, 4, 20, 22, 24, 25, 26]);
    }
}
