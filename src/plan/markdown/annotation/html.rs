#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{Event, Range, Tag, TagEnd};

pub(in super::super) const OPEN: &str = "<!--";
const CLOSE: &str = "-->";

pub(in super::super) struct HtmlComment<'a> {
    pub(super) span: Range<usize>,
    pub(in super::super) inner: &'a str,
}

pub(super) struct CommentScan<'a> {
    pub(super) comments: Vec<HtmlComment<'a>>,
    pub(super) unterminated: Option<HtmlComment<'a>>,
}

pub(super) fn scan_comments(html: &str) -> CommentScan<'_> {
    let mut comments = Vec::new();
    let mut rest = html;
    let mut consumed = 0;
    while let Some((before, after_open)) = rest.split_once(OPEN) {
        let open = consumed + before.len();
        let Some((inner, after_close)) = after_open.split_once(CLOSE) else {
            return CommentScan {
                comments,
                unterminated: Some(HtmlComment {
                    span: open..html.len(),
                    inner: after_open,
                }),
            };
        };
        let end = open + OPEN.len() + inner.len() + CLOSE.len();
        comments.push(HtmlComment {
            span: open..end,
            inner,
        });
        consumed = end;
        rest = after_close;
    }
    CommentScan {
        comments,
        unterminated: None,
    }
}

pub(in super::super) struct FoundComment {
    pub(in super::super) span: Range<usize>,
    pub(in super::super) inner: String,
    pub(in super::super) terminated: bool,
}

struct Piece {
    text_start: usize,
    source_start: usize,
}

#[derive(Default)]
pub(in super::super) struct HtmlAccumulator {
    text: String,
    pieces: Vec<Piece>,
    in_block: bool,
    containers: Vec<Option<Container>>,
}

impl HtmlAccumulator {
    pub(in super::super) fn observe(
        &mut self,
        event: &Event<'_>,
        range: &Range<usize>,
        source: &str,
    ) -> Vec<FoundComment> {
        match event {
            Event::Start(Tag::BlockQuote(_)) | Event::Start(Tag::Item) => {
                let quote = matches!(event, Event::Start(Tag::BlockQuote(_)));
                let container = Container::open(source, range.start, quote, &self.containers);
                self.containers.push(container);
                self.close()
            }
            Event::End(TagEnd::BlockQuote(_)) | Event::End(TagEnd::Item) => {
                self.containers
                    .truncate(self.containers.len().saturating_sub(1));
                self.close()
            }
            Event::Start(Tag::HtmlBlock) => {
                let pending = self.close();
                self.in_block = true;
                pending
            }
            Event::End(TagEnd::HtmlBlock) => {
                self.in_block = false;
                self.close()
            }
            Event::Html(text) => {
                self.push(text, range.start);
                Vec::new()
            }
            Event::InlineHtml(text) => {
                self.push(text, range.start);
                if self.in_block {
                    Vec::new()
                } else {
                    self.close()
                        .into_iter()
                        .map(|comment| FoundComment {
                            inner: unquote_inline_comment(comment.inner, &self.containers),
                            ..comment
                        })
                        .collect()
                }
            }
            _ if self.in_block => Vec::new(),
            _ => self.close(),
        }
    }

    pub(in super::super) fn finish(mut self) -> Vec<FoundComment> {
        self.close()
    }

    fn push(&mut self, text: &str, source_start: usize) {
        if text.is_empty() {
            return;
        }
        self.pieces.push(Piece {
            text_start: self.text.len(),
            source_start,
        });
        self.text.push_str(text);
    }

    fn close(&mut self) -> Vec<FoundComment> {
        if self.text.is_empty() {
            return Vec::new();
        }
        let scan = scan_comments(&self.text);
        let mut found: Vec<FoundComment> = scan
            .comments
            .iter()
            .map(|c| FoundComment {
                span: self.source_span(&c.span),
                inner: c.inner.to_owned(),
                terminated: true,
            })
            .collect();
        if let Some(open) = scan.unterminated {
            found.push(FoundComment {
                span: self.source_span(&open.span),
                inner: open.inner.to_owned(),
                terminated: false,
            });
        }
        self.text.clear();
        self.pieces.clear();
        found
    }

    fn source_span(&self, text_span: &Range<usize>) -> Range<usize> {
        let start = self.source_offset(text_span.start);
        let end = text_span
            .end
            .checked_sub(1)
            .map_or(start, |last| self.source_offset(last) + 1);
        start..end
    }

    fn source_offset(&self, text_offset: usize) -> usize {
        self.pieces
            .iter()
            .rev()
            .find(|piece| piece.text_start <= text_offset)
            .map_or(text_offset, |piece| {
                piece.source_start + (text_offset - piece.text_start)
            })
    }
}

struct Container {
    kind: ContainerKind,
    line_start: usize,
    opening: PrefixPosition,
}

enum ContainerKind {
    Quote,
    Item(usize),
}

impl Container {
    fn open(source: &str, start: usize, quote: bool, parents: &[Option<Self>]) -> Option<Self> {
        let before = source.get(..start)?;
        let line_start = before.rfind(['\r', '\n']).map_or(0, |end| end + 1);
        let line = source.get(line_start..)?;
        let mut prefix = LinePrefix::new(line);
        if let Some(parent) = parents.last() {
            let parent = parent.as_ref()?;
            if parent.line_start == line_start {
                prefix = LinePrefix::at(line, parent.opening)?;
            } else {
                for parent in parents {
                    if !prefix.continue_container(&parent.as_ref()?.kind) {
                        return None;
                    }
                }
            }
        }
        let initial_column = prefix.position.column;
        prefix.spaces(3);
        let kind = if quote {
            if !prefix.marker('>') {
                return None;
            }
            prefix.spaces(1);
            ContainerKind::Quote
        } else {
            if !(prefix.marker('-') || prefix.marker('+') || prefix.marker('*')) {
                let mut digits = 0;
                while digits < 9 {
                    let Some(digit) = prefix.rest.chars().next().filter(char::is_ascii_digit)
                    else {
                        break;
                    };
                    prefix.marker(digit);
                    digits += 1;
                }
                if digits == 0 || !(prefix.marker('.') || prefix.marker(')')) {
                    return None;
                }
            }
            let after_marker = prefix;
            let padding = prefix.spaces(5);
            let default_padding = padding == 5 || prefix.at_end_of_line();
            let indent = if default_padding {
                prefix = after_marker;
                prefix.spaces(1);
                after_marker.position.column - initial_column + 1
            } else if padding == 0 {
                return None;
            } else {
                prefix.position.column - initial_column
            };
            ContainerKind::Item(indent)
        };
        Some(Self {
            kind,
            line_start,
            opening: prefix.position,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct PrefixPosition {
    bytes: usize,
    column: usize,
    tab_remaining: usize,
}

#[derive(Clone, Copy)]
struct LinePrefix<'a> {
    rest: &'a str,
    position: PrefixPosition,
}

impl<'a> LinePrefix<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            rest: line,
            position: PrefixPosition::default(),
        }
    }

    fn at(line: &'a str, position: PrefixPosition) -> Option<Self> {
        line.get(position.bytes..)
            .map(|rest| Self { rest, position })
    }

    fn spaces(&mut self, limit: usize) -> usize {
        let mut consumed = self.position.tab_remaining.min(limit);
        self.position.tab_remaining -= consumed;
        self.position.column += consumed;
        while consumed < limit {
            if let Some(rest) = self.rest.strip_prefix(' ') {
                self.rest = rest;
                self.position.bytes += 1;
                self.position.column += 1;
                consumed += 1;
            } else if let Some(rest) = self.rest.strip_prefix('\t') {
                self.rest = rest;
                self.position.bytes += 1;
                let width = 4 - self.position.column % 4;
                let taken = width.min(limit - consumed);
                self.position.column += taken;
                self.position.tab_remaining = width - taken;
                consumed += taken;
            } else {
                break;
            }
        }
        consumed
    }

    fn marker(&mut self, marker: char) -> bool {
        let Some(rest) = self.rest.strip_prefix(marker) else {
            return false;
        };
        self.rest = rest;
        self.position.bytes += marker.len_utf8();
        self.position.column += 1;
        true
    }

    fn at_end_of_line(&self) -> bool {
        self.rest.is_empty() || self.rest.starts_with(['\r', '\n'])
    }

    fn continue_container(&mut self, kind: &ContainerKind) -> bool {
        let saved = *self;
        let matched = match kind {
            ContainerKind::Quote => {
                self.spaces(3);
                if self.marker('>') {
                    self.spaces(1);
                    true
                } else {
                    false
                }
            }
            ContainerKind::Item(indent) => self.spaces(*indent) == *indent || self.at_end_of_line(),
        };
        if !matched {
            *self = saved;
        }
        matched
    }
}

fn unquote_inline_comment(inner: String, containers: &[Option<Container>]) -> String {
    if !containers.iter().any(|container| {
        matches!(
            container,
            Some(Container {
                kind: ContainerKind::Quote,
                ..
            })
        )
    }) || containers.iter().any(Option::is_none)
        || !inner.contains(['\r', '\n'])
    {
        return inner;
    }
    let mut normalized = String::with_capacity(inner.len());
    let mut lines = inner.split_inclusive(['\r', '\n']);
    if let Some(first) = lines.next() {
        normalized.push_str(first);
    }
    for line in lines {
        let mut prefix = LinePrefix::new(line);
        for container in containers.iter().flatten() {
            if !prefix.continue_container(&container.kind) {
                break;
            }
        }
        normalized.push_str(prefix.rest);
    }
    normalized
}

pub(in super::super) fn strip_spans(slice: &str, spans: &[Range<usize>]) -> Option<String> {
    let mut out = String::with_capacity(slice.len());
    let mut pos = 0;
    for span in spans {
        if span.start > pos {
            out.push_str(slice.get(pos..span.start)?);
        }
        pos = pos.max(span.end);
    }
    out.push_str(slice.get(pos..)?);
    Some(out)
}
