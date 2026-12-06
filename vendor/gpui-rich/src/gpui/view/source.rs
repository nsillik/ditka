//! Source-backed editing integration on [`RichDocumentView`].

use super::*;
use crate::model::inline::StyleSpan;
use crate::model::selection::PathSegment;
use crate::model::source::{
    SourceBias, SourceBlockInteraction, SourceBlockMapping, SourceBuffer, SourceChangeSet,
    SourceEdit, SourceEditError, SourceInlinePresentation, SourceLinePresentation,
    SourcePresentation, SourceRichPresentation, SourceTextMap,
};
use smallvec::smallvec;

#[derive(Clone, Copy)]
struct SourceSelection {
    anchor: usize,
    focus: usize,
    affinity: Affinity,
}

impl SourceSelection {
    fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            focus: offset,
            affinity: Affinity::Downstream,
        }
    }

    fn range(self) -> Range<usize> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    fn mapped(self, change: &SourceChangeSet) -> Self {
        let map = |offset| {
            change
                .map_offset(offset, SourceBias::After)
                .unwrap_or_else(|| {
                    change
                        .changes
                        .iter()
                        .find(|edit| edit.old.contains(&offset))
                        .map_or(offset, |edit| edit.new.end)
                })
        };
        Self {
            anchor: map(self.anchor),
            focus: map(self.focus),
            ..self
        }
    }
}

struct HistoryEntry {
    edits: Vec<SourceEdit>,
    selection: Option<SourceSelection>,
}

struct SourcePreview {
    lines: Range<usize>,
    block: BlockNode,
    interaction: SourceBlockInteraction,
    mapping: SourceBlockMapping,
    text_leaf_ids: Vec<BlockId>,
    projected: bool,
}

impl SourcePreview {
    fn active_text(&self) -> bool {
        self.projected
            && matches!(
                self.mapping,
                SourceBlockMapping::Text(_) | SourceBlockMapping::TextLeaves(_)
            )
    }

    fn leaf_at_offset(&self, offset: usize) -> Option<(BlockId, &SourceTextMap)> {
        let SourceBlockMapping::TextLeaves(maps) = &self.mapping else {
            return None;
        };
        let index = maps.partition_point(|map| map.source.end < offset);
        Some((*self.text_leaf_ids.get(index)?, maps.get(index)?))
    }

    fn leaf_map(&self, id: BlockId) -> Option<&SourceTextMap> {
        let SourceBlockMapping::TextLeaves(maps) = &self.mapping else {
            return None;
        };
        maps.get(self.text_leaf_ids.binary_search(&id).ok()?)
    }
}

pub(super) struct SourceView {
    buffer: SourceBuffer,
    provider: Option<Box<dyn SourcePresentation>>,
    presentation: Vec<SourceLinePresentation>,
    inline_styles: Vec<SourceInlinePresentation>,
    previews: Vec<SourcePreview>,
    preview_selection: Option<(BlockId, BlockId)>,
    previews_dirty: bool,
    reveal_all: bool,
    revealed_by_focus: Option<BlockId>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
}

impl SourceView {
    fn project(&mut self, change: Option<&SourceChangeSet>, document: &mut Document) {
        let SourceRichPresentation {
            lines,
            mut inline_styles,
            mut blocks,
        } = self
            .provider
            .as_mut()
            .map_or_else(SourceRichPresentation::default, |provider| {
                provider.project_rich(&self.buffer, change)
            });
        self.presentation = lines;
        self.presentation.sort_by_key(|entry| entry.line);
        self.presentation.dedup_by_key(|entry| entry.line);
        self.presentation.retain_mut(|entry| {
            let Some(line) = self.buffer.lines().get(entry.line) else {
                return false;
            };
            let text = &self.buffer.text()[line.clone()];
            retain_hidden_ranges(text, &mut entry.hidden);
            true
        });

        inline_styles.sort_by_key(|entry| entry.line);
        inline_styles.dedup_by_key(|entry| entry.line);
        inline_styles.retain_mut(|entry| {
            let Some(line) = self.buffer.lines().get(entry.line) else {
                return false;
            };
            let text = &self.buffer.text()[line.clone()];
            let mut end = 0;
            entry.spans.retain(|span| {
                let range = &span.range;
                if range.start < end || range.is_empty() || text.get(range.clone()).is_none() {
                    return false;
                }
                end = range.end;
                true
            });
            !entry.spans.is_empty()
        });
        self.inline_styles = inline_styles;

        blocks.sort_by_key(|entry| entry.lines.start);
        let mut end = 0;
        self.previews = blocks
            .into_iter()
            .filter_map(|mut entry| {
                if entry.lines.start < end
                    || entry.lines.is_empty()
                    || entry.lines.end > self.buffer.lines().len()
                {
                    return None;
                }
                let mut text_leaf_ids = Vec::new();
                if let SourceBlockMapping::Text(mapping) = &mut entry.mapping {
                    let text = &entry.block.kind.inline_content()?.text;
                    let first = self.buffer.lines().get(entry.lines.start)?;
                    let last = self.buffer.lines().get(entry.lines.end - 1)?;
                    if mapping.source != (first.start..last.end)
                        || !mapping.matches_text(self.buffer.text(), text)
                    {
                        return None;
                    }
                    retain_hidden_ranges(text, &mut mapping.hidden);
                }
                visit_preview_children(&mut entry.block, &mut |id| *id = document.alloc_block_id());
                if let SourceBlockMapping::TextLeaves(maps) = &mut entry.mapping {
                    let first = self.buffer.lines().get(entry.lines.start)?;
                    let last = self.buffer.lines().get(entry.lines.end - 1)?;
                    if entry.interaction != SourceBlockInteraction::Interactive
                        || entry.block.kind.inline_content().is_some()
                        || maps.first()?.source.start != first.start
                        || maps.last()?.source.end != last.end
                        || maps
                            .windows(2)
                            .any(|pair| pair[0].source.end >= pair[1].source.start)
                    {
                        return None;
                    }
                    let mut remaining = maps.iter_mut();
                    let valid = visit_text_leaves(&entry.block, &mut |id, text| {
                        let Some(map) = remaining.next() else {
                            return false;
                        };
                        if !map.matches_text(self.buffer.text(), text) {
                            return false;
                        }
                        retain_hidden_ranges(text, &mut map.hidden);
                        text_leaf_ids.push(id);
                        true
                    });
                    if !valid || remaining.next().is_some() {
                        return None;
                    }
                }
                end = entry.lines.end;
                Some(SourcePreview {
                    lines: entry.lines,
                    block: entry.block,
                    interaction: entry.interaction,
                    mapping: entry.mapping,
                    text_leaf_ids,
                    projected: false,
                })
            })
            .collect();
        self.previews_dirty = true;
    }

    fn preview_at_line(&self, line: usize) -> Option<&SourcePreview> {
        let index = self
            .previews
            .partition_point(|preview| preview.lines.end <= line);
        self.previews
            .get(index)
            .filter(|preview| preview.lines.contains(&line))
    }

    fn line_presentation(&self, index: usize) -> Option<&SourceLinePresentation> {
        let at = self
            .presentation
            .binary_search_by_key(&index, |entry| entry.line)
            .ok()?;
        self.presentation.get(at)
    }
}

fn retain_hidden_ranges(text: &str, ranges: &mut Vec<Range<usize>>) {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut boundaries = text
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .peekable();
    let mut end = 0;
    ranges.retain(|range| {
        if range.is_empty() || end > range.start {
            return false;
        }
        let mut candidate = boundaries.clone();
        let mut is_boundary = |target| {
            while candidate.peek().is_some_and(|&offset| offset < target) {
                candidate.next();
            }
            candidate.peek() == Some(&target)
        };
        if !is_boundary(range.start) || !is_boundary(range.end) {
            return false;
        }
        boundaries = candidate;
        end = range.end;
        true
    });
}

fn visit_preview_children(block: &mut BlockNode, visit: &mut impl FnMut(&mut BlockId)) {
    if let Some(blocks) = block.kind.children_mut() {
        for block in blocks {
            visit(&mut block.id);
            visit_preview_children(block, visit);
        }
    } else if let Some(table) = block.kind.table_block_mut() {
        for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
            visit(&mut cell.id);
            for block in &mut cell.blocks {
                visit(&mut block.id);
                visit_preview_children(block, visit);
            }
        }
    }
}

fn visit_text_leaves(block: &BlockNode, visit: &mut impl FnMut(BlockId, &str) -> bool) -> bool {
    if let Some(content) = block.kind.inline_content() {
        visit(block.id, &content.text)
    } else if let Some(children) = block.kind.children() {
        children.iter().all(|child| visit_text_leaves(child, visit))
    } else if let Some(table) = block.kind.table_block() {
        table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .flat_map(|cell| &cell.blocks)
            .all(|child| visit_text_leaves(child, visit))
    } else {
        true
    }
}

fn swap_preview(block: &mut BlockNode, preview: &mut SourcePreview) {
    std::mem::swap(&mut block.kind, &mut preview.block.kind);
    std::mem::swap(&mut block.style, &mut preview.block.style);
    block.bump_version();
    preview.projected = !preview.projected;
}

fn source_inline(text: &str, spans: &[StyleSpan]) -> InlineContent {
    let mut content = InlineContent::empty();
    let mut end = 0;
    for span in spans {
        content.push_text(&text[end..span.range.start], InlineStyle::default());
        content.push_text(&text[span.range.clone()], span.style.clone());
        end = span.range.end;
    }
    content.push_text(&text[end..], InlineStyle::default());
    content
}

impl RichDocumentView {
    /// Opens exact UTF-8 text in the document editor. Save with `source_buffer().text()` rather
    /// than exporting the derived rich document. Start with plain text or attach a presentation.
    pub fn new_source(source: SourceBuffer, cx: &mut Context<Self>) -> Self {
        let mut view = Self::new_with_config(
            Document::new(),
            ViewConfig {
                policy: InteractionPolicy::editable(),
                ..ViewConfig::default()
            },
            cx,
        );
        view.set_source_buffer(source, cx);
        view
    }

    /// Replaces the exact source buffer, keeping the presentation provider and clearing history.
    pub fn set_source_buffer(&mut self, source: SourceBuffer, cx: &mut Context<Self>) {
        let provider = self
            .source
            .as_mut()
            .and_then(|source| source.provider.take());
        let mut document = Document::new();
        document.config = self.document.config.clone();
        document.stylesheet = self.document.stylesheet.clone();
        self.replace_document(document, cx);
        let mut source = Box::new(SourceView {
            buffer: source,
            provider,
            presentation: Vec::new(),
            reveal_all: false,
            revealed_by_focus: None,
            inline_styles: Vec::new(),
            previews: Vec::new(),
            preview_selection: None,
            previews_dirty: false,
            undo: Vec::new(),
            redo: Vec::new(),
        });
        if source.provider.is_some() {
            source.project(None, &mut self.document);
        }
        self.source = Some(source);
        self.sync_source_lines();
        self.refresh_source_reveal();
        self.resync_layout_with_anchor(None);
        cx.notify();
    }

    /// Authoritative file text and edit revision; the rich block tree is a derived display only.
    pub fn source_buffer(&self) -> Option<&SourceBuffer> {
        self.source.as_ref().map(|source| &source.buffer)
    }

    pub(super) fn source_history_lengths(&self) -> Option<(usize, usize)> {
        let source = self.source.as_ref()?;
        Some((source.undo.len(), source.redo.len()))
    }

    /// Installs a presentation provider without editing the source or affecting its history.
    pub fn set_source_presentation(
        &mut self,
        provider: Option<Box<dyn SourcePresentation>>,
        cx: &mut Context<Self>,
    ) {
        let saved_selection = self.current_source_selection();
        self.discard_source_previews();
        let Some(source) = &mut self.source else {
            return;
        };
        source.provider = provider;
        source.project(None, &mut self.document);
        let scroll = self.flow.capture_anchor(self.scroll_y);
        self.sync_source_lines();
        self.refresh_source_previews();
        if let Some(selection) = saved_selection
            && let (Some(anchor), Some(focus)) = (
                self.source_doc_pos(selection.anchor),
                self.source_doc_pos(selection.focus),
            )
        {
            self.update_selection(
                Some(DocumentSelection::Text {
                    anchor,
                    focus,
                    affinity: selection.affinity,
                    goal_x: None,
                    stored_marks: None,
                }),
                cx,
            );
        }
        self.refresh_source_reveal();
        self.resync_layout_with_anchor(scroll);
        cx.notify();
    }

    /// Switches between projected and raw presentation without creating an undo entry.
    pub fn reveal_source(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let should_change = self
            .source
            .as_ref()
            .is_some_and(|source| source.reveal_all != reveal);
        if !should_change {
            return;
        }
        let saved_selection = self.current_source_selection();
        if let Some(source) = &mut self.source {
            source.reveal_all = reveal;
        }
        let scroll = self.flow.capture_anchor(self.scroll_y);
        self.sync_source_lines();
        self.refresh_source_previews();
        if let Some(selection) = saved_selection
            && let (Some(anchor), Some(focus)) = (
                self.source_doc_pos(selection.anchor),
                self.source_doc_pos(selection.focus),
            )
        {
            self.update_selection(
                Some(DocumentSelection::Text {
                    anchor,
                    focus,
                    affinity: selection.affinity,
                    goal_x: None,
                    stored_marks: None,
                }),
                cx,
            );
        }
        self.refresh_source_reveal();
        self.resync_layout_with_anchor(scroll);
        cx.notify();
    }

    /// Whether the view is showing the raw source instead of its projection.
    pub fn source_syntax_revealed(&self) -> Option<bool> {
        self.source.as_ref().map(|source| source.reveal_all)
    }

    /// Active source selection as ordered file byte offsets, including hidden bytes and separators.
    pub fn source_selection(&self) -> Option<Range<usize>> {
        self.current_source_selection().map(SourceSelection::range)
    }

    /// Places the native selection at file byte offsets without creating an undo entry.
    pub fn select_source(
        &mut self,
        anchor: usize,
        focus: usize,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let (Some(anchor), Some(focus)) = (self.source_doc_pos(anchor), self.source_doc_pos(focus))
        else {
            return CommandOutcome::NoOp;
        };
        self.dispatch_command(
            RichCommand::SetSelection(Some(Box::new(DocumentSelection::Text {
                anchor,
                focus,
                affinity: Affinity::Downstream,
                goal_x: None,
                stored_marks: None,
            }))),
            cx,
        )
    }

    /// Applies a batch of source edits as one undoable operation. A stale revision is rejected.
    /// Like programmatic rich transactions, this deliberately bypasses the user interaction policy.
    pub fn apply_source_edits(
        &mut self,
        revision: u64,
        edits: Vec<SourceEdit>,
        cx: &mut Context<Self>,
    ) -> Result<bool, SourceEditError> {
        self.edit_source(revision, edits, None, cx)
    }

    fn source_offset(&self, position: &DocPos) -> Option<usize> {
        let source = self.source.as_ref()?;
        let buffer = &source.buffer;
        let leaf_id = position.leaf_block_id()?;
        let index = self
            .document
            .top_level_index(position.top_level_block_id()?)?;
        if let Some(preview) = source.preview_at_line(index)
            && preview.projected
            && preview.lines.start == index
            && matches!(preview.mapping, SourceBlockMapping::TextLeaves(_))
        {
            let offset = preview.leaf_map(leaf_id)?.source_offset(position.offset)?;
            return buffer.text().is_char_boundary(offset).then_some(offset);
        }
        if let Some(PathSegment::TableCell { table_id, row, col }) = position.path.first().copied()
        {
            let index = self.document.top_level_index(table_id)?;
            let preview = source
                .previews
                .iter()
                .find(|preview| preview.projected && preview.lines.start == index)?;
            if let SourceBlockMapping::Table { cells, .. } = &preview.mapping {
                let cell_map = cells.get(row)?.get(col)?;
                let offset = cell_map.range.start + position.offset.min(cell_map.range.len());
                return buffer.text().is_char_boundary(offset).then_some(offset);
            }
        }
        if position.top_level_block_id()? != leaf_id {
            return None;
        }
        if let Some(preview) = source.preview_at_line(index)
            && preview.projected
            && preview.lines.start == index
            && let SourceBlockMapping::Text(mapping) = &preview.mapping
        {
            let offset = mapping.source_offset(position.offset)?;
            return buffer.text().is_char_boundary(offset).then_some(offset);
        }
        if let Some(preview) = source
            .previews
            .iter()
            .find(|preview| preview.projected && preview.lines.start == index)
            && let SourceBlockMapping::CodeBlock {
                body_lines,
                closing_line,
                ..
            } = &preview.mapping
        {
            if body_lines.is_empty() {
                let offset = closing_line
                    .and_then(|line| buffer.lines().get(line).map(|range| range.start))
                    .or_else(|| {
                        buffer
                            .lines()
                            .get(preview.lines.start)
                            .map(|range| range.end)
                    })?;
                return buffer.text().is_char_boundary(offset).then_some(offset);
            }
            let mut local_cursor = 0usize;
            for (line_pos, line_range) in body_lines.iter().enumerate() {
                let line_len = line_range.len();
                if position.offset <= local_cursor + line_len {
                    let offset = line_range.start + (position.offset - local_cursor);
                    return buffer.text().is_char_boundary(offset).then_some(offset);
                }
                local_cursor += line_len + 1;
                if line_pos + 1 == body_lines.len() {
                    let offset = line_range.end;
                    return buffer.text().is_char_boundary(offset).then_some(offset);
                }
            }
        }
        let line = buffer.lines().get(index)?;
        let offset = line.start + position.offset.min(line.len());
        buffer.text().is_char_boundary(offset).then_some(offset)
    }

    fn source_doc_pos(&self, offset: usize) -> Option<DocPos> {
        let source = self.source.as_ref()?;
        let buffer = &source.buffer;
        if !buffer.text().is_char_boundary(offset) {
            return None;
        }
        let (index, local) = buffer.line_position(offset)?;
        if let Some(preview) = source
            .preview_at_line(index)
            .filter(|preview| preview.projected)
        {
            match &preview.mapping {
                SourceBlockMapping::Table { cells, .. } => {
                    for (row_index, row_cells) in cells.iter().enumerate() {
                        for (col_index, cell_map) in row_cells.iter().enumerate() {
                            if cell_map.range.start <= offset && offset <= cell_map.range.end {
                                let table_block = self.document.blocks.get(preview.lines.start)?;
                                let table = table_block.kind.table_block()?;
                                let para_id = table
                                    .rows
                                    .get(row_index)?
                                    .cells
                                    .get(col_index)?
                                    .blocks
                                    .first()?
                                    .id;
                                return Some(DocPos {
                                    path: smallvec![
                                        PathSegment::TableCell {
                                            table_id: table_block.id,
                                            row: row_index,
                                            col: col_index,
                                        },
                                        PathSegment::Block(para_id),
                                    ],
                                    offset: offset - cell_map.range.start,
                                });
                            }
                        }
                    }
                }
                SourceBlockMapping::Text(mapping) => {
                    let id = self.document.blocks.get(preview.lines.start)?.id;
                    let local = mapping.projected_offset(offset.max(mapping.source.start))?;
                    return Some(DocPos::top_level(id, local));
                }
                SourceBlockMapping::TextLeaves(_) => {
                    let (id, mapping) = preview.leaf_at_offset(offset)?;
                    let local = mapping.projected_offset(offset.max(mapping.source.start))?;
                    return self.document.doc_pos_for_block(id, local);
                }
                SourceBlockMapping::CodeBlock {
                    body_lines,
                    closing_line,
                    ..
                } => {
                    let block_id = self.document.blocks.get(preview.lines.start)?.id;
                    if body_lines.is_empty() {
                        let empty_offset = closing_line
                            .and_then(|line| buffer.lines().get(line).map(|range| range.start))
                            .or_else(|| {
                                buffer
                                    .lines()
                                    .get(preview.lines.start)
                                    .map(|range| range.end)
                            });
                        if empty_offset == Some(offset) {
                            return Some(DocPos::top_level(block_id, 0));
                        }
                    } else {
                        let mut local_cursor = 0usize;
                        for line_range in body_lines {
                            if line_range.start <= offset && offset <= line_range.end {
                                return Some(DocPos::top_level(
                                    block_id,
                                    local_cursor + (offset - line_range.start),
                                ));
                            }
                            local_cursor += line_range.len() + 1;
                        }
                    }
                }
                SourceBlockMapping::Opaque => {}
            }
        }
        Some(DocPos::top_level(
            self.document.blocks.get(index)?.id,
            local,
        ))
    }

    fn mapped_text_boundary(&self, offset: usize, unit: MoveUnit, backward: bool) -> Option<usize> {
        let source = self.source.as_ref()?;
        let (line, _) = source.buffer.line_position(offset)?;
        let preview = source
            .preview_at_line(line)
            .filter(|preview| preview.projected)?;
        let (mapping, block) = match &preview.mapping {
            SourceBlockMapping::Text(mapping) => {
                (mapping, self.document.blocks.get(preview.lines.start)?)
            }
            SourceBlockMapping::TextLeaves(_) => {
                let (id, mapping) = preview.leaf_at_offset(offset)?;
                (mapping, self.document.find_block(id)?)
            }
            _ => return None,
        };
        let local = mapping.projected_offset(offset)?;
        let text = &block.kind.inline_content()?.text;
        let boundary = match (unit, backward) {
            (MoveUnit::Grapheme, true) => previous_grapheme_boundary(text, local),
            (MoveUnit::Grapheme, false) => next_grapheme_boundary(text, local),
            (MoveUnit::Word, true) => previous_word_boundary(text, local),
            (MoveUnit::Word, false) => next_word_boundary(text, local),
            _ => return None,
        };
        if boundary == local {
            return None;
        }
        mapping
            .source_offset(boundary)
            .filter(|&mapped| mapped != offset)
    }

    pub(super) fn source_line_text(&self, pos: &DocPos) -> Option<&str> {
        let leaf_id = pos.leaf_block_id()?;
        if let Some(index) = self.document.top_level_index(leaf_id) {
            if self.source.as_ref().is_some_and(|source| {
                source
                    .previews
                    .iter()
                    .any(|preview| preview.projected && preview.lines.start == index)
            }) {
                return self
                    .document
                    .blocks
                    .get(index)?
                    .kind
                    .inline_content()
                    .map(|content| content.text.as_str());
            }
            let source = self.source_buffer()?;
            return source.text().get(source.lines().get(index)?.clone());
        }
        self.document
            .find_block(leaf_id)?
            .kind
            .inline_content()
            .map(|content| content.text.as_str())
    }

    pub(super) fn map_source_canvas_hit(
        &self,
        canvas_y: f32,
        hit: Option<crate::layout::flow::CanvasHitResult>,
    ) -> Option<crate::layout::flow::CanvasHitResult> {
        let Some(source) = self
            .source
            .as_ref()
            .filter(|source| !source.previews.is_empty())
        else {
            return hit;
        };
        let Some(index) = self
            .flow
            .canvas_block_index(canvas_y, self.document.blocks.len())
        else {
            return hit;
        };
        let Ok(preview_index) = source
            .previews
            .binary_search_by_key(&index, |preview| preview.lines.start)
        else {
            return hit;
        };
        let preview = &source.previews[preview_index];
        if !preview.projected || preview.interaction == SourceBlockInteraction::Interactive {
            return hit;
        }
        if hit
            .as_ref()
            .is_some_and(|hit| hit.code_block_copy.is_some())
        {
            return hit;
        }
        Some(crate::layout::flow::CanvasHitResult {
            pos: DocPos::top_level(self.document.blocks[index].id, 0),
            affinity: Affinity::Downstream,
            hit: crate::layout::line::HitResult {
                offset: 0,
                affinity: Affinity::Downstream,
                inline_object: None,
                link: None,
            },
            toggled_heading: None,
            toggled_checklist: None,
            code_block_copy: None,
            code_block_language: None,
        })
    }

    fn current_source_selection(&self) -> Option<SourceSelection> {
        let DocumentSelection::Text {
            anchor,
            focus,
            affinity,
            ..
        } = self.selection.as_ref()?
        else {
            return None;
        };
        Some(SourceSelection {
            anchor: self.source_offset(anchor)?,
            focus: self.source_offset(focus)?,
            affinity: *affinity,
        })
    }

    fn restore_source_previews(&mut self) {
        let Some(source) = &mut self.source else {
            return;
        };
        for preview in &mut source.previews {
            if preview.projected {
                swap_preview(&mut self.document.blocks[preview.lines.start], preview);
            }
        }
        source.previews_dirty = true;
        self.flow.set_source_hidden_blocks(Vec::new());
    }

    fn discard_source_previews(&mut self) {
        self.restore_source_previews();
        if let Some(source) = &mut self.source {
            for preview in &mut source.previews {
                visit_preview_children(&mut preview.block, &mut |id| {
                    self.flow.cache.set_source_hidden_ranges(*id, &[]);
                    self.flow.cache.invalidate_block(*id);
                });
            }
        }
    }

    fn sync_source_lines(&mut self) -> ChangeSet {
        self.restore_source_previews();
        let Some(source) = &mut self.source else {
            return ChangeSet::default();
        };
        let source_lines = source.buffer.lines();
        let text = source.buffer.text();
        let previous = &self.document.blocks;
        let same_line = |block: &BlockNode, line: &Range<usize>| {
            block
                .kind
                .inline_content()
                .is_some_and(|content| content.text == text[line.clone()])
        };
        let prefix = previous
            .iter()
            .zip(source_lines)
            .take_while(|(block, line)| same_line(block, line))
            .count();
        let suffix = previous[prefix..]
            .iter()
            .rev()
            .zip(source_lines[prefix..].iter().rev())
            .take_while(|(block, line)| same_line(block, line))
            .count();
        let old_end = previous.len() - suffix;
        let new_end = source_lines.len() - suffix;
        let reuse_end = old_end.min(new_end);
        let mut changes = ChangeSet {
            structure_changed: old_end != new_end,
            ..Default::default()
        };
        for (block, line) in self.document.blocks[prefix..reuse_end]
            .iter_mut()
            .zip(&source_lines[prefix..reuse_end])
        {
            let mut content = InlineContent::empty();
            content.push_text(&text[line.clone()], Default::default());
            block.kind = BlockKind::paragraph(content);
            block.bump_version();
            changes.dirty_blocks.push(block.id);
        }
        for block in &self.document.blocks[reuse_end..old_end] {
            self.flow
                .set_source_hidden_ranges(&self.document, block.id, &[]);
            self.flow.cache.invalidate_block(block.id);
        }
        if new_end > reuse_end {
            let added: Vec<_> = source_lines[reuse_end..new_end]
                .iter()
                .map(|line| {
                    let mut content = InlineContent::empty();
                    content.push_text(&text[line.clone()], Default::default());
                    let id = self.document.alloc_block_id();
                    changes.dirty_blocks.push(id);
                    BlockNode::new(id, BlockKind::paragraph(content), BlockStyle::default())
                })
                .collect();
            self.document.blocks.splice(reuse_end..old_end, added);
        } else {
            self.document.blocks.drain(reuse_end..old_end);
        }
        let mut entries = source.presentation.iter().peekable();
        let mut inline_styles = source.inline_styles.iter().peekable();
        for index in 0..self.document.blocks.len() {
            let presentation = entries.next_if(|entry| entry.line == index);
            let block = &mut self.document.blocks[index];
            let style = if source.reveal_all {
                BlockStyle::default()
            } else {
                presentation
                    .map(|entry| entry.style.clone())
                    .unwrap_or_default()
            };
            if block.style != style {
                block.style = style;
                block.bump_version();
            }
            let spans = inline_styles
                .next_if(|entry| entry.line == index)
                .filter(|_| !source.reveal_all)
                .map_or(&[][..], |entry| entry.spans.as_slice());
            let inline_style = InlineStyle::default();
            if let Some(content) = block.kind.inline_content_mut()
                && !content
                    .spans
                    .iter()
                    .filter(|span| span.style != inline_style)
                    .eq(spans.iter())
            {
                *content = source_inline(&content.text, spans);
                block.bump_version();
            }
            let id = block.id;
            let ranges = if source.reveal_all || source.revealed_by_focus == Some(id) {
                &[][..]
            } else {
                presentation.map_or(&[][..], |entry| entry.hidden.as_slice())
            };
            self.flow
                .set_source_hidden_ranges(&self.document, id, ranges);
        }
        changes
    }

    fn sync_preview_hidden_ranges(&mut self) {
        let Some(source) = &self.source else {
            return;
        };
        let mut updates: Vec<(BlockId, Vec<Range<usize>>)> = Vec::new();
        for preview in &source.previews {
            if !preview.projected {
                continue;
            }
            if let SourceBlockMapping::Text(mapping) = &preview.mapping {
                if let Some(block) = self.document.blocks.get(preview.lines.start) {
                    let ranges = if source.revealed_by_focus == Some(block.id) {
                        Vec::new()
                    } else {
                        mapping.hidden.clone()
                    };
                    updates.push((block.id, ranges));
                }
                continue;
            }
            if let SourceBlockMapping::TextLeaves(maps) = &preview.mapping {
                for (&id, mapping) in preview.text_leaf_ids.iter().zip(maps) {
                    let ranges = if source.revealed_by_focus == Some(id) {
                        Vec::new()
                    } else {
                        mapping.hidden.clone()
                    };
                    updates.push((id, ranges));
                }
                continue;
            }
            let SourceBlockMapping::Table { cells, .. } = &preview.mapping else {
                continue;
            };
            let Some(table) = self
                .document
                .blocks
                .get(preview.lines.start)
                .and_then(|block| block.kind.table_block())
            else {
                continue;
            };
            for (row_index, row) in table.rows.iter().enumerate() {
                for (col_index, cell) in row.cells.iter().enumerate() {
                    let Some(para) = cell.blocks.first() else {
                        continue;
                    };
                    let hidden = if source.reveal_all || source.revealed_by_focus == Some(para.id) {
                        Vec::new()
                    } else {
                        cells
                            .get(row_index)
                            .and_then(|row_cells| row_cells.get(col_index))
                            .map(|cell_map| cell_map.hidden.clone())
                            .unwrap_or_default()
                    };
                    updates.push((para.id, hidden));
                }
            }
        }
        for (block_id, ranges) in updates {
            self.flow
                .set_source_hidden_ranges(&self.document, block_id, &ranges);
        }
    }

    fn lookup_source_hidden_ranges(&self, block_id: BlockId) -> Option<(usize, &[Range<usize>])> {
        let source = self.source.as_ref()?;
        if let Some(index) = self.document.top_level_index(block_id) {
            if let Some(preview) = source.preview_at_line(index)
                && preview.projected
                && preview.lines.start == index
                && let SourceBlockMapping::Text(mapping) = &preview.mapping
            {
                let content = self.document.blocks.get(index)?.kind.inline_content()?;
                return Some((content.len(), &mapping.hidden));
            }
            let line_len = source.buffer.lines().get(index)?.len();
            let hidden = source.line_presentation(index)?.hidden.as_slice();
            return Some((line_len, hidden));
        }
        for preview in &source.previews {
            if !preview.projected {
                continue;
            }
            if let Some(mapping) = preview.leaf_map(block_id) {
                let content = self.document.find_block(block_id)?.kind.inline_content()?;
                return Some((content.len(), &mapping.hidden));
            }
            let SourceBlockMapping::Table { cells, .. } = &preview.mapping else {
                continue;
            };
            let Some(table) = self
                .document
                .blocks
                .get(preview.lines.start)
                .and_then(|block| block.kind.table_block())
            else {
                continue;
            };
            for (row_index, row) in table.rows.iter().enumerate() {
                for (col_index, cell) in row.cells.iter().enumerate() {
                    if cell.blocks.first().is_some_and(|para| para.id == block_id) {
                        let cell_map = cells.get(row_index)?.get(col_index)?;
                        return Some((cell_map.range.len(), cell_map.hidden.as_slice()));
                    }
                }
            }
        }
        None
    }

    fn refresh_source_previews(&mut self) {
        let Some(source) = &mut self.source else {
            return;
        };
        if source.previews.is_empty() {
            return;
        }
        let selection = match &self.selection {
            Some(DocumentSelection::Text { anchor, focus, .. }) => {
                anchor.top_level_block_id().zip(focus.top_level_block_id())
            }
            _ => None,
        };
        if !source.previews_dirty && source.preview_selection == selection {
            return;
        }
        source.preview_selection = selection;
        let selected_lines = selection.and_then(|(anchor, focus)| {
            let anchor = self.document.top_level_index(anchor)?;
            let focus = self.document.top_level_index(focus)?;
            Some(anchor.min(focus)..anchor.max(focus) + 1)
        });
        source.previews_dirty = false;
        let mut covered = Vec::new();
        let mut changed = false;
        for preview in &mut source.previews {
            let project = !source.reveal_all
                && match preview.interaction {
                    SourceBlockInteraction::Interactive => true,
                    SourceBlockInteraction::CollapseOnFocus => {
                        !selected_lines.as_ref().is_some_and(|selection| {
                            selection.start < preview.lines.end
                                && preview.lines.start < selection.end
                        })
                    }
                };
            let block = &mut self.document.blocks[preview.lines.start];
            if project != preview.projected {
                swap_preview(block, preview);
                self.flow.cache.invalidate_block(block.id);
                if !project && matches!(preview.mapping, SourceBlockMapping::Text(_)) {
                    let index = preview.lines.start;
                    let ranges = if source.reveal_all || source.revealed_by_focus == Some(block.id)
                    {
                        &[][..]
                    } else {
                        source
                            .presentation
                            .binary_search_by_key(&index, |entry| entry.line)
                            .ok()
                            .map_or(&[][..], |entry| {
                                source.presentation[entry].hidden.as_slice()
                            })
                    };
                    self.flow.cache.set_source_hidden_ranges(block.id, ranges);
                }
                changed = true;
            }
            if project && preview.lines.len() > 1 {
                covered.push(preview.lines.start + 1..preview.lines.end);
            }
        }
        self.flow.set_source_hidden_blocks(covered);
        self.sync_preview_hidden_ranges();
        if changed {
            let scroll = self.flow.capture_anchor(self.scroll_y);
            self.resync_layout_with_anchor(scroll);
        }
    }

    pub(crate) fn refresh_source_reveal(&mut self) {
        self.refresh_source_previews();
        let focus = match &self.selection {
            Some(DocumentSelection::Text { focus, .. }) => Some(focus.clone()),
            _ => None,
        };
        let next = self
            .ime_preedit
            .as_ref()
            .map(|preedit| preedit.block_id)
            .or_else(|| {
                let focus = focus.as_ref()?;
                let id = focus.leaf_block_id()?;
                let (line_len, hidden) = self.lookup_source_hidden_ranges(id)?;
                hidden
                    .iter()
                    .any(|range| {
                        if range.end == line_len && range.start != 0 {
                            range.start < focus.offset && focus.offset <= range.end
                        } else {
                            range.contains(&focus.offset) && (range.start != 0 || focus.offset != 0)
                        }
                    })
                    .then_some(id)
            });
        let (previous, reveal_all) = {
            let Some(source) = &mut self.source else {
                return;
            };
            (
                std::mem::replace(&mut source.revealed_by_focus, next),
                source.reveal_all,
            )
        };
        if previous == next || reveal_all {
            return;
        }
        if let Some(previous) = previous {
            let ranges = self
                .lookup_source_hidden_ranges(previous)
                .map(|(_, ranges)| ranges.to_vec())
                .unwrap_or_default();
            self.flow
                .set_source_hidden_ranges(&self.document, previous, &ranges);
        }
        if let Some(next) = next {
            self.flow
                .set_source_hidden_ranges(&self.document, next, &[]);
        }
    }

    fn finish_source_edit(
        &mut self,
        change: SourceChangeSet,
        selection: Option<SourceSelection>,
        cx: &mut Context<Self>,
    ) {
        let scroll = self.flow.capture_anchor(self.scroll_y);
        self.ime_preedit = None;
        self.discard_source_previews();
        if let Some(source) = &mut self.source {
            source.project(Some(&change), &mut self.document);
        }
        let changes = self.sync_source_lines();
        self.refresh_source_previews();
        let selection = selection.and_then(|selection| {
            Some(DocumentSelection::Text {
                anchor: self.source_doc_pos(selection.anchor)?,
                focus: self.source_doc_pos(selection.focus)?,
                affinity: selection.affinity,
                goal_x: None,
                stored_marks: None,
            })
        });
        self.update_selection(selection, cx);
        self.refresh_source_reveal();
        self.resync_layout_with_anchor(scroll);
        self.pending_reveal = self.active_text_selection().map(|(_, focus, _)| focus);
        self.notify_transaction_applied(changes, cx);
        self.reset_caret_blink(cx);
        cx.emit(RichDocumentEvent::SourceEdited { change });
        cx.notify();
    }

    fn edit_source(
        &mut self,
        revision: u64,
        edits: Vec<SourceEdit>,
        caret_after: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Result<bool, SourceEditError> {
        let previous = self.current_source_selection();
        let source = self
            .source
            .as_mut()
            .ok_or(SourceEditError::NotSourceBacked)?;
        let Some(applied) = source.buffer.apply(revision, edits)? else {
            return Ok(false);
        };
        let next = caret_after
            .map(SourceSelection::caret)
            .or_else(|| previous.map(|selection| selection.mapped(&applied.changes)));
        source.undo.push(HistoryEntry {
            edits: applied.inverse,
            selection: previous,
        });
        source.redo.clear();
        self.finish_source_edit(applied.changes, next, cx);
        Ok(true)
    }

    fn source_history(&mut self, redo: bool, cx: &mut Context<Self>) -> CommandOutcome {
        let previous = self.current_source_selection();
        let Some(source) = &mut self.source else {
            return CommandOutcome::NoOp;
        };
        let (from, to) = if redo {
            (&mut source.redo, &mut source.undo)
        } else {
            (&mut source.undo, &mut source.redo)
        };
        let Some(entry) = from.pop() else {
            return CommandOutcome::NoOp;
        };
        match source.buffer.apply(source.buffer.revision(), entry.edits) {
            Ok(Some(applied)) => {
                to.push(HistoryEntry {
                    edits: applied.inverse,
                    selection: previous,
                });
                self.finish_source_edit(applied.changes, entry.selection, cx);
                CommandOutcome::Executed
            }
            Ok(None) => CommandOutcome::NoOp,
            Err(error) => {
                eprintln!("gpui-rich source history: {error}");
                CommandOutcome::NoOp
            }
        }
    }

    fn source_replace(
        &mut self,
        revision: u64,
        range: Range<usize>,
        text: String,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let caret = range.start + text.len();
        let replaced_selection = !range.is_empty();
        match self.edit_source(revision, vec![SourceEdit { range, text }], Some(caret), cx) {
            Ok(true) => CommandOutcome::Executed,
            Ok(false) if replaced_selection => self.select_source(caret, caret, cx),
            Ok(false) => CommandOutcome::NoOp,
            Err(error) => {
                eprintln!("gpui-rich source edit: {error}");
                CommandOutcome::NoOp
            }
        }
    }

    fn move_source_caret(
        &mut self,
        direction: MoveDirection,
        unit: MoveUnit,
        extend: bool,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let Some(buffer) = self.source_buffer() else {
            return CommandOutcome::NoOp;
        };
        let text = buffer.text();
        let backward = matches!(direction, MoveDirection::Backward | MoveDirection::Up);
        let Some(current) = self.current_source_selection() else {
            let offset = if backward { text.len() } else { 0 };
            return self.select_source(offset, offset, cx);
        };
        let mut affinity = Affinity::Downstream;
        let mut goal_x = None;
        let next = match unit {
            MoveUnit::Grapheme if !extend && current.anchor != current.focus => {
                let range = current.range();
                Some(if backward { range.start } else { range.end })
            }
            MoveUnit::Grapheme | MoveUnit::Word => Some(
                self.mapped_text_boundary(current.focus, unit, backward)
                    .unwrap_or_else(|| match (unit, backward) {
                        (MoveUnit::Word, true) => previous_word_boundary(text, current.focus),
                        (MoveUnit::Word, false) => next_word_boundary(text, current.focus),
                        (_, true) => previous_grapheme_boundary(text, current.focus),
                        (_, false) => next_grapheme_boundary(text, current.focus),
                    }),
            ),
            MoveUnit::DocumentBoundary => Some(if backward { 0 } else { text.len() }),
            MoveUnit::Paragraph => buffer.line_position(current.focus).and_then(|(line, _)| {
                let source = self.source.as_ref()?;
                if let Some(preview) = source
                    .preview_at_line(line)
                    .filter(|preview| preview.active_text())
                    && let SourceBlockMapping::TextLeaves(maps) = &preview.mapping
                {
                    let index = maps.partition_point(|map| map.source.end < current.focus);
                    let adjacent = if backward {
                        index.checked_sub(1)
                    } else {
                        Some(index + 1)
                    };
                    if let Some(map) = adjacent.and_then(|index| maps.get(index)) {
                        return Some(map.source.start);
                    }
                }
                let paragraph = |line| {
                    source
                        .preview_at_line(line)
                        .filter(|preview| preview.active_text())
                };
                let current = paragraph(line);
                let adjacent = if backward {
                    current
                        .map_or(line, |preview| preview.lines.start)
                        .checked_sub(1)?
                } else {
                    current.map_or(line + 1, |preview| preview.lines.end)
                };
                if backward
                    && let Some(preview) = paragraph(adjacent)
                    && let SourceBlockMapping::TextLeaves(maps) = &preview.mapping
                {
                    return maps.last().map(|map| map.source.start);
                }
                let start = paragraph(adjacent).map_or(adjacent, |preview| preview.lines.start);
                buffer.lines().get(start).map(|range| range.start)
            }),
            MoveUnit::LineBoundary => buffer.line_position(current.focus).and_then(|(line, _)| {
                let line = buffer.lines().get(line)?;
                let cached = self.source_doc_pos(current.focus).and_then(|mut pos| {
                    let (offset, edge_affinity) =
                        self.flow
                            .cached_line_boundary(&pos, current.affinity, !backward)?;
                    pos.offset = offset;
                    Some((self.source_offset(&pos)?, edge_affinity))
                });
                Some(if let Some((offset, edge_affinity)) = cached {
                    affinity = edge_affinity;
                    offset
                } else if backward {
                    line.start
                } else {
                    line.end
                })
            }),
            MoveUnit::Line => buffer
                .line_position(current.focus)
                .and_then(|(line, column)| {
                    let previous_goal = match &self.selection {
                        Some(DocumentSelection::Text { goal_x, .. }) => *goal_x,
                        _ => None,
                    };
                    let adjacent = if backward {
                        line.checked_sub(1)
                    } else {
                        Some(line + 1)
                    };
                    let cached = self.source_doc_pos(current.focus).and_then(|pos| {
                        self.flow.cached_vertical_move(
                            &pos,
                            current.affinity,
                            previous_goal,
                            if backward { -1 } else { 1 },
                            &self.document,
                            f32::from(self.last_viewport_bounds.size.width).max(200.0),
                            self.zoom,
                        )
                    });
                    if let Some((pos, hit_affinity, hit_goal)) = cached {
                        goal_x = Some(hit_goal);
                        if let Some(offset) = self.source_offset(&pos)
                            && buffer.line_position(offset).is_some_and(|(hit_line, _)| {
                                hit_line == line
                                    || self
                                        .source
                                        .as_ref()
                                        .and_then(|source| source.preview_at_line(line))
                                        .is_some_and(|preview| {
                                            preview.active_text()
                                                && preview.lines.contains(&hit_line)
                                        })
                                    || (adjacent == Some(hit_line)
                                        && self.flow.is_visible(hit_line)
                                        && self.document.blocks[hit_line].kind.is_paragraph())
                            })
                        {
                            affinity = hit_affinity;
                            return Some(offset);
                        }
                    }
                    let target = buffer.lines().get(adjacent?)?;
                    Some(text.floor_char_boundary(target.start + column.min(target.len())))
                }),
        };
        let Some(next) = next.and_then(|offset| self.source_doc_pos(offset)) else {
            return CommandOutcome::NoOp;
        };
        let anchor = if extend {
            self.source_doc_pos(current.anchor)
                .unwrap_or_else(|| next.clone())
        } else {
            next.clone()
        };
        self.ime_preedit = None;
        let changed = self.update_selection(
            Some(DocumentSelection::Text {
                anchor,
                focus: next,
                affinity,
                goal_x,
                stored_marks: None,
            }),
            cx,
        );
        if changed {
            self.pending_reveal = self.active_text_selection().map(|(_, focus, _)| focus);
            self.reset_caret_blink(cx);
            self.ensure_caret_visible();
            CommandOutcome::Executed
        } else {
            CommandOutcome::NoOp
        }
    }

    fn active_source_table_cell(&self) -> Option<(BlockId, usize, usize, Range<usize>)> {
        let source = self.source.as_ref()?;
        let DocumentSelection::Text { focus, .. } = self.selection.as_ref()? else {
            return None;
        };
        let PathSegment::TableCell { table_id, row, col } = *focus.path.first()? else {
            return None;
        };
        let index = self.document.top_level_index(table_id)?;
        let preview = source
            .previews
            .iter()
            .find(|preview| preview.projected && preview.lines.start == index)?;
        let SourceBlockMapping::Table { cells, .. } = &preview.mapping else {
            return None;
        };
        let range = cells.get(row)?.get(col)?.range.clone();
        Some((table_id, row, col, range))
    }

    fn active_empty_code_block_line_break(&self) -> Option<String> {
        let source = self.source.as_ref()?;
        let DocumentSelection::Text { focus, .. } = self.selection.as_ref()? else {
            return None;
        };
        let leaf_id = focus.leaf_block_id()?;
        let index = self.document.top_level_index(leaf_id)?;
        let preview = source
            .previews
            .iter()
            .find(|preview| preview.projected && preview.lines.start == index)?;
        let SourceBlockMapping::CodeBlock {
            body_lines,
            closing_line: Some(_),
            ..
        } = &preview.mapping
        else {
            return None;
        };
        if !body_lines.is_empty() {
            return None;
        }
        Some(source.buffer.line_break_at(preview.lines.start).to_owned())
    }

    fn active_source_code_block_bounds(&self) -> Option<Range<usize>> {
        let source = self.source.as_ref()?;
        let DocumentSelection::Text { focus, .. } = self.selection.as_ref()? else {
            return None;
        };
        let leaf_id = focus.leaf_block_id()?;
        let index = self.document.top_level_index(leaf_id)?;
        let preview = source
            .previews
            .iter()
            .find(|preview| preview.projected && preview.lines.start == index)?;
        let SourceBlockMapping::CodeBlock { body_lines, .. } = &preview.mapping else {
            return None;
        };
        let first = body_lines.first()?;
        let last = body_lines.last()?;
        Some(first.start..last.end)
    }

    fn sanitize_table_cell_text(text: &str) -> String {
        let normalized = text.replace("\r\n", "<br>").replace(['\n', '\r'], "<br>");
        let mut output = String::with_capacity(normalized.len());
        let mut escaped = false;
        for ch in normalized.chars() {
            if escaped {
                output.push(ch);
                escaped = false;
            } else if ch == '\\' {
                output.push(ch);
                escaped = true;
            } else if ch == '|' {
                output.push_str("\\|");
            } else {
                output.push(ch);
            }
        }
        output
    }

    fn execute_source_extension_edit(
        &mut self,
        revision: u64,
        invocation: &ExtensionInvocation,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let CommandExecutionResult::Edit {
            transaction: Some(transaction),
            ..
        } = self.extensions.execute_extension_command(
            invocation,
            &self.document,
            self.selection.as_ref(),
        )
        else {
            return CommandOutcome::NoOp;
        };
        if transaction.steps.is_empty() {
            return CommandOutcome::NoOp;
        }
        let mut simulated = self.document.clone();
        let applied = simulated.apply(*transaction);
        if !applied.change_set.document_changed() {
            return CommandOutcome::NoOp;
        }
        let edits = {
            let Some(source) = &mut self.source else {
                return CommandOutcome::NoOp;
            };
            let Some(provider) = source.provider.as_mut() else {
                return CommandOutcome::RejectedByPolicy;
            };
            let mut collected = Vec::new();
            for preview in &source.previews {
                if !preview.projected {
                    continue;
                }
                let Some(before) = self.document.blocks.get(preview.lines.start) else {
                    continue;
                };
                let Some(after) = simulated.blocks.get(preview.lines.start) else {
                    continue;
                };
                if before.version != after.version
                    && let Some(block_edits) =
                        provider.serialize_block(&source.buffer, preview.lines.clone(), after)
                {
                    collected.extend(block_edits);
                }
            }
            collected
        };
        if edits.is_empty() {
            return CommandOutcome::RejectedByPolicy;
        }
        match self.apply_source_edits(revision, edits, cx) {
            Ok(true) => CommandOutcome::Executed,
            Ok(false) => CommandOutcome::NoOp,
            Err(error) => {
                eprintln!("gpui-rich source extension serialize: {error}");
                CommandOutcome::NoOp
            }
        }
    }

    pub(super) fn execute_source_command(
        &mut self,
        command: &RichCommand,
        cx: &mut Context<Self>,
    ) -> Option<CommandOutcome> {
        let source = self.source_buffer()?;
        let selection = self.current_source_selection();
        let revision = source.revision();
        let selection_range = || selection.map(SourceSelection::range).unwrap_or(0..0);
        let in_table_cell = self.active_source_table_cell();
        let in_code_block = self.active_source_code_block_bounds();
        let has_collapse_previews = self.source.as_ref().is_some_and(|source| {
            source
                .previews
                .iter()
                .any(|preview| preview.interaction == SourceBlockInteraction::CollapseOnFocus)
        });
        let outcome = match command {
            RichCommand::SelectAll => {
                let anchor = self.source_doc_pos(0)?;
                let focus = self.source_doc_pos(source.text().len())?;
                self.ime_preedit = None;
                if self.update_selection(
                    Some(DocumentSelection::Text {
                        anchor,
                        focus,
                        affinity: Affinity::Downstream,
                        goal_x: None,
                        stored_marks: None,
                    }),
                    cx,
                ) {
                    CommandOutcome::Executed
                } else {
                    CommandOutcome::NoOp
                }
            }
            RichCommand::MoveCaret {
                direction,
                unit,
                extend_selection,
            } if has_collapse_previews
                || (*unit == MoveUnit::Paragraph
                    && self.source.as_ref().is_some_and(|source| {
                        source.previews.iter().any(SourcePreview::active_text)
                    })) =>
            {
                self.move_source_caret(*direction, *unit, *extend_selection, cx)
            }
            RichCommand::Undo => self.source_history(false, cx),
            RichCommand::Redo => self.source_history(true, cx),
            RichCommand::InsertText(text) | RichCommand::PasteText(text) => {
                if let Some(line_break) = self.active_empty_code_block_line_break() {
                    let range = selection_range();
                    let caret = range.start + text.len();
                    let edit_text = format!("{text}{line_break}");
                    match self.edit_source(
                        revision,
                        vec![SourceEdit {
                            range,
                            text: edit_text,
                        }],
                        Some(caret),
                        cx,
                    ) {
                        Ok(true) => CommandOutcome::Executed,
                        Ok(false) => CommandOutcome::NoOp,
                        Err(error) => {
                            eprintln!("gpui-rich source edit: {error}");
                            CommandOutcome::NoOp
                        }
                    }
                } else {
                    let inserted = if in_table_cell.is_some() {
                        Self::sanitize_table_cell_text(text)
                    } else {
                        text.clone()
                    };
                    self.source_replace(revision, selection_range(), inserted, cx)
                }
            }
            RichCommand::ReplaceText { range, text } => {
                let Some(start) = self.source_offset(&range.start) else {
                    return Some(CommandOutcome::NoOp);
                };
                let Some(end) = self.source_offset(&range.end) else {
                    return Some(CommandOutcome::NoOp);
                };
                let inserted = if in_table_cell.is_some() {
                    Self::sanitize_table_cell_text(text)
                } else {
                    text.clone()
                };
                self.source_replace(revision, start.min(end)..start.max(end), inserted, cx)
            }
            RichCommand::PasteHtml { html, plain_text } => {
                let raw = plain_text
                    .clone()
                    .unwrap_or_else(|| ClipboardFragment::from_html(html).to_plain_text());
                let text = if in_table_cell.is_some() {
                    Self::sanitize_table_cell_text(&raw)
                } else {
                    raw
                };
                self.source_replace(revision, selection_range(), text, cx)
            }
            RichCommand::PasteFragment {
                fragment,
                plain_text,
                ..
            } => {
                let raw = plain_text
                    .clone()
                    .unwrap_or_else(|| fragment.to_plain_text());
                let text = if in_table_cell.is_some() {
                    Self::sanitize_table_cell_text(&raw)
                } else {
                    raw
                };
                self.source_replace(revision, selection_range(), text, cx)
            }
            RichCommand::InsertSoftBreak if in_table_cell.is_some() => {
                self.source_replace(revision, selection_range(), "<br>".into(), cx)
            }
            RichCommand::SplitBlock if in_table_cell.is_some() => {
                let Some((table_id, row, col, _)) = in_table_cell else {
                    return Some(CommandOutcome::NoOp);
                };
                let next_pos = self
                    .document
                    .find_block(table_id)
                    .and_then(|block| block.kind.table_block())
                    .and_then(|table| {
                        let next_row = table.rows.get(row + 1)?;
                        let cell = next_row.cells.get(col)?;
                        let para = cell.blocks.first()?;
                        Some(DocPos {
                            path: smallvec![
                                PathSegment::TableCell {
                                    table_id,
                                    row: row + 1,
                                    col,
                                },
                                PathSegment::Block(para.id),
                            ],
                            offset: 0,
                        })
                    });
                if let Some(pos) = next_pos {
                    let next_selection = DocumentSelection::caret(pos, Affinity::Downstream);
                    self.update_selection(Some(next_selection), cx);
                    self.reset_caret_blink(cx);
                    self.ensure_caret_visible();
                    CommandOutcome::Executed
                } else {
                    CommandOutcome::NoOp
                }
            }
            RichCommand::SplitBlock | RichCommand::InsertSoftBreak => {
                let range = selection_range();
                let line = source
                    .line_position(range.start)
                    .map_or(0, |(line, _)| line);
                let planned = self.source.as_mut().and_then(|source| {
                    if source.reveal_all
                        || source.preview_at_line(line).is_some_and(|preview| {
                            !matches!(
                                preview.mapping,
                                SourceBlockMapping::Text(_) | SourceBlockMapping::TextLeaves(_)
                            )
                        })
                    {
                        return None;
                    }
                    source
                        .provider
                        .as_mut()?
                        .plan_edit(&source.buffer, range.clone(), command)
                });
                if let Some(edits) = planned {
                    let caret = match edits.as_slice() {
                        [edit] if edit.range == range => Some(range.start + edit.text.len()),
                        _ => None,
                    };
                    match self.edit_source(revision, edits, caret, cx) {
                        Ok(true) => CommandOutcome::Executed,
                        Ok(false) => CommandOutcome::NoOp,
                        Err(error) => {
                            eprintln!("gpui-rich source line break: {error}");
                            CommandOutcome::NoOp
                        }
                    }
                } else {
                    let separator = self.source.as_ref()?.buffer.line_break_at(line).to_owned();
                    self.source_replace(revision, range, separator, cx)
                }
            }
            RichCommand::Delete { direction, unit } => {
                let Some(selection) = selection else {
                    return Some(CommandOutcome::NoOp);
                };
                let mut range = selection.range();
                if range.is_empty() {
                    let offset = range.start;
                    let text = source.text();
                    use input::{
                        next_grapheme_boundary, next_word_boundary, previous_grapheme_boundary,
                        previous_word_boundary,
                    };
                    let backward = matches!(direction, MoveDirection::Backward | MoveDirection::Up);
                    let mapped = self.mapped_text_boundary(offset, *unit, backward);
                    let mut boundary = match (unit, backward) {
                        _ if mapped.is_some() => mapped.unwrap_or(offset),
                        (MoveUnit::Word, true) => previous_word_boundary(text, offset),
                        (MoveUnit::Word, false) => next_word_boundary(text, offset),
                        (MoveUnit::LineBoundary, _) => self
                            .source_doc_pos(offset)
                            .and_then(|mut pos| {
                                let (local, _) = self.flow.cached_line_boundary(
                                    &pos,
                                    selection.affinity,
                                    !backward,
                                )?;
                                pos.offset = local;
                                self.source_offset(&pos)
                            })
                            .unwrap_or(offset),
                        (MoveUnit::DocumentBoundary, true) => 0,
                        (MoveUnit::DocumentBoundary, false) => text.len(),
                        (_, true) => previous_grapheme_boundary(text, offset),
                        (_, false) => next_grapheme_boundary(text, offset),
                    };
                    if let Some((_, _, _, cell_bounds)) = &in_table_cell {
                        boundary = boundary.clamp(cell_bounds.start, cell_bounds.end);
                    } else if let Some(code_bounds) = &in_code_block {
                        boundary = boundary.clamp(code_bounds.start, code_bounds.end);
                    }
                    range = boundary.min(offset)..boundary.max(offset);
                }
                self.source_replace(revision, range, String::new(), cx)
            }
            RichCommand::Indent if in_table_cell.is_none() => {
                self.source_replace(revision, selection_range(), "\t".into(), cx)
            }
            RichCommand::Indent | RichCommand::Outdent if in_table_cell.is_some() => {
                return None;
            }
            RichCommand::Extension(invocation) if command.is_document_mutation() => {
                let planned = {
                    let source = self.source.as_mut()?;
                    source.provider.as_mut().and_then(|provider| {
                        provider.plan_edit(&source.buffer, selection_range(), command)
                    })
                };
                if let Some(edits) = planned {
                    match self.apply_source_edits(revision, edits, cx) {
                        Ok(true) => CommandOutcome::Executed,
                        Ok(false) => CommandOutcome::NoOp,
                        Err(error) => {
                            eprintln!("gpui-rich source extension edit: {error}");
                            CommandOutcome::NoOp
                        }
                    }
                } else {
                    self.execute_source_extension_edit(revision, invocation, cx)
                }
            }
            command if command.is_document_mutation() => {
                let source = self.source.as_mut()?;
                let Some(edits) = source.provider.as_mut().and_then(|provider| {
                    provider.plan_edit(&source.buffer, selection_range(), command)
                }) else {
                    return Some(CommandOutcome::RejectedByPolicy);
                };
                match self.apply_source_edits(revision, edits, cx) {
                    Ok(true) => CommandOutcome::Executed,
                    Ok(false) => CommandOutcome::NoOp,
                    Err(error) => {
                        eprintln!("gpui-rich source extension edit: {error}");
                        CommandOutcome::NoOp
                    }
                }
            }
            _ => return None,
        };
        Some(outcome)
    }
}
