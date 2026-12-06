// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! A display projection over exact Markdown bytes. Syntax is never hidden or rewritten.
use crate::theme::{Palette, heading_scale};
use gpui_kit::{App, Context, Hsla, KeyBinding, Rgba, point, px};
use gpui_rich::{
    gpui::{
        theme::{RichTheme, ScrollbarVisibility},
        view::{self as actions, *},
    },
    model::{
        command::{InteractionPolicy, RichCommand},
        inline::StyleSpan,
        query::SelectionState,
        selection::{DocPos, DocumentSelection},
        source::*,
        style::*,
    },
};
use markdown::mdast::Node;
use std::{collections::HashMap, ops::Range};

pub use gpui_rich::gpui::view::{RichDocumentEvent, RichDocumentView, RichEditor};

pub fn color(hsla: Hsla) -> RgbaColor {
    let c = Rgba::from(hsla);
    RgbaColor::rgba(
        (c.r * 255.).round() as u8,
        (c.g * 255.).round() as u8,
        (c.b * 255.).round() as u8,
        (c.a * 255.).round() as u8,
    )
}

pub fn stylesheet(size: f32, dark: bool) -> StyleSheet {
    let p = Palette::new(dark);
    let mut styles = HashMap::new();
    for level in 0..=7 {
        let (family, scale, weight, height) = match level {
            0 => ("Menlo", 1., FontWeight::NORMAL, 1.6),
            7 => ("Menlo", 0.70, FontWeight::NORMAL, 1.65),
            n => (
                "Menlo",
                heading_scale(n),
                if n == 1 {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                },
                1.35,
            ),
        };
        let id = style_id(level);
        styles.insert(
            id,
            NamedStyle {
                id,
                name: format!("Source {level}"),
                text: {
                    let mut s = InlineStyle::default()
                        .with_font_size(size * scale * 0.75)
                        .with_weight(weight)
                        .with_color(color(p.ink));
                    s.font_family = Some(family.into());
                    s
                },
                space_before_pt: 0.,
                space_after_pt: 0.,
                line_height: LineHeight::ExactPt(size * scale * height * 0.75),
            },
        );
    }
    StyleSheet { styles }
}
fn style_id(level: u8) -> StyleId {
    if level == 0 {
        StyleId::NORMAL
    } else {
        StyleId(100 + level as u32)
    }
}

pub fn configure(
    view: &mut RichDocumentView,
    size: f32,
    dark: bool,
    cx: &mut Context<RichDocumentView>,
) {
    let p = Palette::new(dark);
    let mut theme = if dark {
        RichTheme::dark()
    } else {
        RichTheme::light()
    };
    theme.canvas.desk_background = p.paper;
    theme.canvas.surface_background = p.paper;
    theme.canvas.text = p.ink;
    theme.canvas.muted_text = p.muted;
    theme.canvas.caret_color = p.ink;
    theme.canvas.selection_background = p.accent.alpha(0.22);
    theme.scrollbar.visibility = ScrollbarVisibility::Hidden;
    let mut policy = InteractionPolicy::editable();
    policy.editing.rich_paste = false;
    policy.editing.formatting.enabled = false;
    policy.editing.tables.enabled = false;
    policy.editing.input_rules = false;
    policy.reading.links = false;
    view.configure(
        ViewConfigPatch::new()
            .with_policy(ConfigChange::Set(policy))
            .with_theme(ConfigChange::Set(ThemeSource::Explicit(Box::new(theme))))
            .with_style_override(ConfigChange::Set(stylesheet(size, dark)))
            .with_open_external_links(ConfigChange::Set(false)),
        cx,
    );
    view.set_source_presentation(Some(Box::new(MarkdownPresentation { size, dark })), cx);
}

pub fn new(
    text: String,
    size: f32,
    dark: bool,
    cx: &mut Context<RichDocumentView>,
) -> RichDocumentView {
    let mut view = RichDocumentView::new(gpui_rich::prelude::Document::new(), cx);
    view.dispatch_programmatic_command(
        RichCommand::SetHorizontalLayout(HorizontalLayout::Fill),
        cx,
    );
    view.dispatch_programmatic_command(RichCommand::SetMargins(Edges::all(0.)), cx);
    view.set_source_buffer(SourceBuffer::new(text), cx);
    configure(&mut view, size, dark, cx);
    view
}

pub fn text(view: &RichDocumentView) -> &str {
    view.source_buffer().unwrap().text()
}
fn source_offset(view: &RichDocumentView, pos: &DocPos) -> Option<usize> {
    let id = pos.leaf_block_id()?;
    let line = view.document().top_level_index(id)?;
    let range = view.source_buffer()?.lines().get(line)?;
    Some(range.start + pos.offset.min(range.len()))
}
pub fn cursor(view: &RichDocumentView) -> usize {
    if let Some(DocumentSelection::Text { focus, .. }) = view.query(SelectionState).selection {
        if let Some(offset) = source_offset(view, &focus) {
            return offset;
        }
    }
    view.source_selection().map_or(0, |s| s.end)
}
pub fn cursor_position(view: &RichDocumentView) -> (usize, usize) {
    let buffer = view.source_buffer().unwrap();
    let offset = cursor(view);
    let (line, _) = buffer.line_position(offset).unwrap_or((0, 0));
    let column = buffer.text()[buffer.lines()[line].start..offset]
        .chars()
        .count();
    (line, column)
}
pub fn kill_line(view: &mut RichDocumentView, cx: &mut Context<RichDocumentView>) {
    let buffer = view.source_buffer().unwrap();
    let offset = cursor(view);
    let (line, _) = buffer.line_position(offset).unwrap_or((0, 0));
    let end = buffer.lines()[line].end;
    let end = if offset == end {
        buffer.lines().get(line + 1).map_or(end, |r| r.start)
    } else {
        end
    };
    let revision = buffer.revision();
    let selection = view
        .source_selection()
        .filter(|r| !r.is_empty())
        .unwrap_or(offset..end);
    if !selection.is_empty() {
        let _ = view.apply_source_edits(
            revision,
            vec![SourceEdit {
                range: selection,
                text: String::new(),
            }],
            cx,
        );
    }
}
pub fn top_offset(view: &RichDocumentView) -> usize {
    if let Some(bounds) = view.query(ViewportBounds) {
        for dy in [1., 4., 10., 20., 40.] {
            if let Some(pos) = view
                .query(HitTestPoint(point(
                    bounds.left() + px(1.),
                    bounds.top() + px(dy),
                )))
                .and_then(|hit| hit.pos)
            {
                if let Some(offset) = source_offset(view, &pos) {
                    return offset;
                }
            }
        }
    }
    cursor(view)
}
pub fn align(view: &mut RichDocumentView, cx: &mut Context<RichDocumentView>) -> bool {
    let (Some(caret), Some(viewport)) = (view.query(CaretBounds), view.query(ViewportBounds))
    else {
        return false;
    };
    view.dispatch_command(
        RichCommand::ScrollBy {
            delta_x: 0.,
            delta_y: (viewport.top() - caret.top()).into(),
        },
        cx,
    );
    true
}

pub struct MarkdownPresentation {
    pub size: f32,
    pub dark: bool,
}
impl SourcePresentation for MarkdownPresentation {
    fn project(
        &mut self,
        source: &SourceBuffer,
        change: Option<&SourceChangeSet>,
    ) -> Vec<SourceLinePresentation> {
        self.project_rich(source, change).lines
    }
    fn project_rich(
        &mut self,
        source: &SourceBuffer,
        _: Option<&SourceChangeSet>,
    ) -> SourceRichPresentation {
        let mut projection = Projection {
            source,
            levels: vec![0; source.lines().len()],
            spans: vec![vec![]; source.lines().len()],
            size: self.size,
            palette: Palette::new(self.dark),
            dark: self.dark,
        };
        if let Ok(root) = markdown::to_mdast(source.text(), &markdown::ParseOptions::gfm()) {
            projection.visit(&root);
        }
        SourceRichPresentation {
            lines: projection
                .levels
                .into_iter()
                .enumerate()
                .map(|(line, level)| SourceLinePresentation {
                    line,
                    style: BlockStyle::named(style_id(level)),
                    hidden: vec![],
                })
                .collect(),
            inline_styles: projection
                .spans
                .into_iter()
                .enumerate()
                .filter_map(|(line, spans)| {
                    let spans = normalize(spans);
                    (!spans.is_empty()).then_some(SourceInlinePresentation { line, spans })
                })
                .collect(),
            blocks: vec![],
        }
    }
}
struct Projection<'a> {
    source: &'a SourceBuffer,
    levels: Vec<u8>,
    spans: Vec<Vec<StyleSpan>>,
    size: f32,
    palette: Palette,
    dark: bool,
}
impl Projection<'_> {
    fn span(&mut self, range: Range<usize>, style: InlineStyle) {
        let Some((first, _)) = self.source.line_position(range.start) else {
            return;
        };
        for line in first..self.source.lines().len() {
            let r = &self.source.lines()[line];
            if r.start >= range.end {
                break;
            }
            let a = r.start.max(range.start);
            let b = r.end.min(range.end);
            if a < b {
                self.spans[line].push(StyleSpan {
                    range: a - r.start..b - r.start,
                    style: style.clone(),
                });
            }
        }
    }
    fn visit(&mut self, node: &Node) {
        let Some(pos) = node.position() else { return };
        let range = pos.start.offset..pos.end.offset;
        let muted = InlineStyle::default().with_color(color(self.palette.muted));
        match node {
            Node::Heading(h) => {
                for n in pos.start.line - 1..pos.end.line {
                    self.levels[n] = h.depth;
                }
            }
            Node::Strong(_) => self.span(range.clone(), InlineStyle::bold()),
            Node::Emphasis(_) => self.span(range.clone(), InlineStyle::italic()),
            Node::Delete(_) => self.span(
                range.clone(),
                InlineStyle::default().with_strikethrough(true),
            ),
            Node::Blockquote(_) => self.span(range.clone(), muted.clone()),
            Node::Link(_) | Node::LinkReference(_) => self.span(
                range.clone(),
                InlineStyle::default().with_color(color(self.palette.accent)),
            ),
            Node::InlineCode(_) => self.span(range.clone(), {
                let mut s = InlineStyle::default()
                    .with_font_size(self.size * 0.75 * 0.75)
                    .with_color(color(self.palette.ink));
                s.font_family = Some("Menlo".into());
                s.background = Some(color(self.palette.code));
                s
            }),
            Node::Code(code) => {
                for n in pos.start.line - 1..pos.end.line {
                    self.levels[n] = 7;
                }
                self.span(range.clone(), {
                    let mut s = InlineStyle::default();
                    s.background = Some(color(self.palette.code));
                    s
                });
                let first = &self.source.lines()[pos.start.line - 1];
                let fence = self.source.text()[first.clone()]
                    .trim_start()
                    .starts_with(['`', '~']);
                let start_line = pos.start.line - 1 + usize::from(fence);
                let end_line = if fence && pos.end.line > pos.start.line {
                    let last =
                        self.source.text()[self.source.lines()[pos.end.line - 1].clone()].trim();
                    if last.starts_with("```") || last.starts_with("~~~") {
                        pos.end.line - 1
                    } else {
                        pos.end.line
                    }
                } else {
                    pos.end.line
                };
                if fence {
                    self.span(first.clone(), muted.clone());
                }
                if end_line < pos.end.line {
                    self.span(self.source.lines()[end_line].clone(), muted.clone());
                }
                if start_line < end_line {
                    let a = self.source.lines()[start_line].start;
                    let b = self.source.lines()[end_line - 1].end;
                    for (r, s) in crate::syntax::highlight(
                        &self.source.text()[a..b],
                        code.lang.as_deref().unwrap_or(""),
                        self.dark,
                    ) {
                        self.span(a + r.start..a + r.end, {
                            let mut result = InlineStyle::default();
                            result.color = s.color.map(color);
                            result.weight = s.font_weight.map(|w| FontWeight(w.0 as u16));
                            result.italic = s.font_style.map(|s| s == gpui_kit::FontStyle::Italic);
                            result
                        });
                    }
                }
                return;
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            // Soften delimiters without removing them. Leaf text is left untouched.
            if matches!(
                node,
                Node::Heading(_)
                    | Node::Strong(_)
                    | Node::Emphasis(_)
                    | Node::Delete(_)
                    | Node::Link(_)
                    | Node::LinkReference(_)
            ) {
                if let (Some(first), Some(last)) = (
                    children.first().and_then(Node::position),
                    children.last().and_then(Node::position),
                ) {
                    self.span(range.start..first.start.offset, muted.clone());
                    self.span(last.end.offset..range.end, muted);
                }
            }
            for child in children {
                self.visit(child);
            }
        }
    }
}
fn normalize(spans: Vec<StyleSpan>) -> Vec<StyleSpan> {
    // Sweep boundaries instead of comparing every token with every other token.
    // Long single-line JSON/code fences must not make typing quadratic.
    let mut events = Vec::with_capacity(spans.len() * 2);
    for (id, span) in spans.iter().enumerate() {
        events.push((span.range.start, true, id));
        events.push((span.range.end, false, id));
    }
    events.sort_unstable();
    let mut active = std::collections::BTreeSet::new();
    let mut result: Vec<StyleSpan> = Vec::new();
    let mut index = 0;
    while index < events.len() {
        let start = events[index].0;
        while index < events.len() && events[index].0 == start {
            let (_, add, id) = events[index];
            if add {
                active.insert(id);
            } else {
                active.remove(&id);
            }
            index += 1;
        }
        let Some(&(end, _, _)) = events.get(index) else {
            break;
        };
        if !active.is_empty() {
            let style = active.iter().fold(InlineStyle::default(), |style, &id| {
                style.merge(&spans[id].style)
            });
            if let Some(last) = result
                .last_mut()
                .filter(|last| last.range.end == start && last.style == style)
            {
                last.range.end = end;
            } else {
                result.push(StyleSpan {
                    range: start..end,
                    style,
                });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_exact_unicode_source_with_nested_marks_and_fences() {
        let text = "# Héllo **世界**\r\n\r\nBody ***bold italic*** and `x`.\r\n\r\n```rust\r\nfn main() { println!(\"hi\"); }\r\n```\r\n";
        let buffer = SourceBuffer::new(text.into());
        let projection = MarkdownPresentation {
            size: 19.,
            dark: true,
        }
        .project_rich(&buffer, None);
        assert_eq!(buffer.text(), text);
        assert!(projection.blocks.is_empty());
        assert!(projection.lines.iter().all(|line| line.hidden.is_empty()));
        assert_eq!(projection.lines[0].style.named_style, Some(style_id(1)));
        assert_eq!(projection.lines[5].style.named_style, Some(style_id(7)));
        let body = projection
            .inline_styles
            .iter()
            .find(|line| line.line == 2)
            .unwrap();
        assert!(
            body.spans
                .iter()
                .any(|span| span.style.weight == Some(FontWeight::BOLD)
                    && span.style.italic == Some(true))
        );
        let code = projection
            .inline_styles
            .iter()
            .find(|line| line.line == 5)
            .unwrap();
        let colors: std::collections::HashSet<_> = code
            .spans
            .iter()
            .filter_map(|span| span.style.color.map(|c| (c.r, c.g, c.b)))
            .collect();
        assert!(colors.len() >= 3, "Rust tokens have distinct colors");
        for line in &projection.inline_styles {
            let raw = &text[buffer.lines()[line.line].clone()];
            assert!(
                line.spans
                    .iter()
                    .all(|s| raw.get(s.range.clone()).is_some())
            );
            assert!(
                line.spans
                    .windows(2)
                    .all(|s| s[0].range.end <= s[1].range.start)
            );
        }
    }

    #[test]
    fn heading_metrics_and_theme_match_reader_at_every_zoom() {
        for size in [14., 19., 26.] {
            for dark in [false, true] {
                let sheet = stylesheet(size, dark);
                for level in 1..=6 {
                    let heading = &sheet.styles[&style_id(level)];
                    assert_eq!(
                        heading.text.font_size_pt,
                        Some(size * heading_scale(level) * 0.75)
                    );
                    assert_eq!(heading.text.color, Some(color(Palette::new(dark).ink)));
                    assert_eq!(heading.text.font_family.as_deref(), Some("Menlo"));
                    assert_eq!(
                        heading.text.weight,
                        Some(if level == 1 {
                            FontWeight::BOLD
                        } else {
                            FontWeight::SEMIBOLD
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn unfinished_fence_and_setext_heading_remain_editable_source_lines() {
        let buffer = SourceBuffer::new("Title\n=====\n\n```rust\nlet value = 1;\n".into());
        let projection = MarkdownPresentation {
            size: 19.,
            dark: false,
        }
        .project_rich(&buffer, None);
        assert_eq!(projection.lines.len(), buffer.lines().len());
        assert_eq!(projection.lines[0].style.named_style, Some(style_id(1)));
        assert_eq!(projection.lines[4].style.named_style, Some(style_id(7)));
        assert!(projection.lines.iter().all(|l| l.hidden.is_empty()));
    }
}

pub fn bind_keys(cx: &mut App) {
    use actions::*;
    let c = Some("RichDocument");
    cx.bind_keys([
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", PastePlainText, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
        KeyBinding::new("left", MoveLeft, c),
        KeyBinding::new("right", MoveRight, c),
        KeyBinding::new("up", MoveUp, c),
        KeyBinding::new("down", MoveDown, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("alt-left", MoveWordLeft, c),
        KeyBinding::new("alt-right", MoveWordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", MoveLineStart, c),
        KeyBinding::new("cmd-right", MoveLineEnd, c),
        KeyBinding::new("cmd-shift-left", SelectLineStart, c),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, c),
        KeyBinding::new("cmd-up", MoveDocStart, c),
        KeyBinding::new("cmd-down", MoveDocEnd, c),
        KeyBinding::new("cmd-shift-up", SelectDocStart, c),
        KeyBinding::new("cmd-shift-down", SelectDocEnd, c),
        KeyBinding::new("home", MoveLineStart, c),
        KeyBinding::new("end", MoveLineEnd, c),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("alt-backspace", BackspaceWord, c),
        KeyBinding::new("alt-delete", DeleteWord, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("shift-enter", SoftBreak, c),
        KeyBinding::new("tab", Indent, c),
        KeyBinding::new("shift-tab", Outdent, c),
        KeyBinding::new("ctrl-n", MoveDown, c),
        KeyBinding::new("ctrl-p", MoveUp, c),
        KeyBinding::new("ctrl-f", MoveRight, c),
        KeyBinding::new("ctrl-b", MoveLeft, c),
        KeyBinding::new("ctrl-a", MoveLineStart, c),
        KeyBinding::new("ctrl-e", MoveLineEnd, c),
        KeyBinding::new("alt-f", MoveWordRight, c),
        KeyBinding::new("alt-b", MoveWordLeft, c),
        KeyBinding::new("ctrl-d", Delete, c),
        KeyBinding::new("ctrl-h", Backspace, c),
    ]);
}
