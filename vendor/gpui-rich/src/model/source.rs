//! Source-backed editing, independent of the native rich document format.

use crate::model::block::BlockNode;
use crate::model::command::RichCommand;
use crate::model::inline::StyleSpan;
use crate::model::style::BlockStyle;
use std::ops::Range;
use std::sync::Arc;

/// Single UTF-8 byte-range replacement applied to a [`SourceBuffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEdit {
    /// UTF-8 byte range in the source before the transaction.
    pub range: Range<usize>,
    pub text: String,
}

/// Boundary tie-breaking bias when mapping an offset at the start of a [`SourceChange`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceBias {
    Before,
    After,
}

/// Old and new UTF-8 byte ranges for a single applied replacement in a [`SourceChangeSet`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceChange {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// Applied changes in old/new source coordinates, in increasing order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceChangeSet {
    pub before_revision: u64,
    pub revision: u64,
    pub changes: Vec<SourceChange>,
}

impl SourceChangeSet {
    /// Returns `None` for a position strictly inside removed text. At the start of a change,
    /// `bias` selects the boundary before or after the replacement.
    pub fn map_offset(&self, offset: usize, bias: SourceBias) -> Option<usize> {
        let mut old_end = 0;
        let mut new_end = 0;
        for change in &self.changes {
            if offset < change.old.start {
                break;
            }
            if offset == change.old.start {
                return Some(match bias {
                    SourceBias::Before => change.new.start,
                    SourceBias::After => change.new.end,
                });
            }
            if offset < change.old.end {
                return None;
            }
            old_end = change.old.end;
            new_end = change.new.end;
        }
        new_end.checked_add(offset - old_end)
    }
}

/// Error returned when a source-backed edit fails validation or revision checks.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SourceEditError {
    NotSourceBacked,
    StaleRevision { expected: u64, actual: u64 },
    InvalidRange(Range<usize>),
    OverlappingEdits,
}

impl std::fmt::Display for SourceEditError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSourceBacked => formatter.write_str("view is not source-backed"),
            Self::StaleRevision { expected, actual } => {
                write!(
                    formatter,
                    "expected source revision {expected}, found {actual}"
                )
            }
            Self::InvalidRange(range) => write!(formatter, "invalid UTF-8 source range {range:?}"),
            Self::OverlappingEdits => formatter.write_str("source edits overlap"),
        }
    }
}

impl std::error::Error for SourceEditError {}

/// Output of applying edits to a [`SourceBuffer`], pairing the change map with inverse edits.
pub struct AppliedSourceEdit {
    pub changes: SourceChangeSet,
    pub inverse: Vec<SourceEdit>,
}

/// Exact UTF-8 file contents. Line separators are never normalized in storage.
#[derive(Clone, Debug)]
pub struct SourceBuffer {
    text: String,
    lines: Vec<Range<usize>>,
    revision: u64,
}

impl SourceBuffer {
    pub fn new(text: String) -> Self {
        let mut lines = Vec::new();
        index_lines(&text, &mut lines);
        Self {
            text,
            lines,
            revision: 0,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Line contents, excluding the exact separators retained between ranges in `text()`.
    /// Includes a trailing empty line when the file ends with a separator.
    pub fn lines(&self) -> &[Range<usize>] {
        &self.lines
    }

    /// Line and local byte offset. A position inside CRLF resolves to the following line.
    pub fn line_position(&self, offset: usize) -> Option<(usize, usize)> {
        if !self.text.is_char_boundary(offset) {
            return None;
        }
        let index = self.lines.partition_point(|line| line.end < offset);
        let line = self.lines.get(index)?;
        Some((index, offset.saturating_sub(line.start)))
    }

    /// The local separator to use for Enter. Preserve adjacent line endings in mixed files.
    pub fn line_break_at(&self, line: usize) -> &str {
        let separator = |index: usize| {
            let end = self.lines.get(index)?.end;
            let next = self.lines.get(index + 1)?.start;
            self.text.get(end..next)
        };
        separator(line)
            .or_else(|| line.checked_sub(1).and_then(separator))
            .unwrap_or("\n")
    }

    /// Applies an atomic batch in pre-edit coordinates and returns its inverse in new coordinates.
    /// Adjacent edits are treated as one replacement; no-op batches do not advance the revision.
    pub fn apply(
        &mut self,
        expected_revision: u64,
        mut edits: Vec<SourceEdit>,
    ) -> Result<Option<AppliedSourceEdit>, SourceEditError> {
        if expected_revision != self.revision {
            return Err(SourceEditError::StaleRevision {
                expected: expected_revision,
                actual: self.revision,
            });
        }
        edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
        let mut merged: Vec<SourceEdit> = Vec::with_capacity(edits.len());
        for edit in edits {
            if self.text.get(edit.range.clone()).is_none() {
                return Err(SourceEditError::InvalidRange(edit.range));
            }
            if let Some(previous) = merged.last_mut() {
                if previous.range.end > edit.range.start {
                    return Err(SourceEditError::OverlappingEdits);
                }
                if previous.range.end == edit.range.start {
                    previous.range.end = edit.range.end;
                    previous.text.push_str(&edit.text);
                    continue;
                }
            }
            merged.push(edit);
        }
        merged.retain(|edit| self.text[edit.range.clone()] != edit.text);
        if merged.is_empty() {
            return Ok(None);
        }
        let mut inverse = Vec::with_capacity(merged.len());
        let mut changes = Vec::with_capacity(merged.len());
        let mut old_end = 0;
        let mut new_end = 0;
        for edit in &merged {
            let start = new_end + (edit.range.start - old_end);
            old_end = edit.range.end;
            new_end = start + edit.text.len();
            let new = start..new_end;
            inverse.push(SourceEdit {
                range: new.clone(),
                text: self.text[edit.range.clone()].to_owned(),
            });
            changes.push(SourceChange {
                old: edit.range.clone(),
                new,
            });
        }
        let [only] = merged.as_slice() else {
            let mut output = String::with_capacity(new_end + (self.text.len() - old_end));
            let mut cursor = 0;
            for edit in &merged {
                output.push_str(&self.text[cursor..edit.range.start]);
                output.push_str(&edit.text);
                cursor = edit.range.end;
            }
            output.push_str(&self.text[cursor..]);
            self.text = output;
            return Ok(Some(self.finish(changes, inverse)));
        };
        self.text.replace_range(only.range.clone(), &only.text);
        Ok(Some(self.finish(changes, inverse)))
    }

    fn finish(
        &mut self,
        changes: Vec<SourceChange>,
        inverse: Vec<SourceEdit>,
    ) -> AppliedSourceEdit {
        self.lines.clear();
        index_lines(&self.text, &mut self.lines);
        let before_revision = self.revision;
        self.revision += 1;
        AppliedSourceEdit {
            changes: SourceChangeSet {
                before_revision,
                revision: self.revision,
                changes,
            },
            inverse,
        }
    }
}

fn index_lines(text: &str, lines: &mut Vec<Range<usize>>) {
    let mut start = 0;
    let mut bytes = text.bytes().enumerate().peekable();
    while let Some((offset, byte)) = bytes.next() {
        if matches!(byte, b'\r' | b'\n') {
            lines.push(start..offset);
            start = offset + 1;
            if byte == b'\r' && bytes.next_if(|&(_, byte)| byte == b'\n').is_some() {
                start += 1;
            }
        }
    }
    lines.push(start..text.len());
}

/// Visual properties of a source line. Ranges are grapheme-aligned and line-local.
/// No part of this output is written to the source file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceLinePresentation {
    pub line: usize,
    pub style: BlockStyle,
    pub hidden: Vec<Range<usize>>,
}

/// Rich source-derived presentation. All ranges refer to the unmodified source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceRichPresentation {
    pub lines: Vec<SourceLinePresentation>,
    pub inline_styles: Vec<SourceInlinePresentation>,
    pub blocks: Vec<SourceBlockPresentation>,
}

/// Inline [`StyleSpan`] overrides projected onto a single physical source line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceInlinePresentation {
    pub line: usize,
    /// Sorted, non-overlapping byte slices of the original source line.
    /// Plain gaps need not be included.
    pub spans: Vec<StyleSpan>,
}

/// How a projected block behaves when clicked or focused in source-preserving mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceBlockInteraction {
    /// Stays rendered and directly interactable like normal rich mode. Only
    /// `reveal_source(true)` expands it to raw source lines.
    #[default]
    Interactive,
    /// Expands back to raw source lines whenever clicked or intersected by the selection.
    CollapseOnFocus,
}

/// Source byte mapping for a single table cell inside a projected table block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTableCellMap {
    /// UTF-8 byte range of the cell's text content in [`SourceBuffer`].
    pub range: Range<usize>,
    /// Cell-local byte ranges of inline syntax markers hidden as ghost tags.
    pub hidden: Vec<Range<usize>>,
}

/// Byte mapping for a projected inline block that copies source text with substitutions.
/// Both endpoints of a substitution are caret stops; interior offsets snap to its start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTextMap {
    /// Absolute byte range covered by the block, including physical line separators.
    pub source: Range<usize>,
    /// Nonempty, ordered substitutions. `old` is absolute; `new` is block-local.
    /// Between substitutions the source and projected text must match byte for byte.
    pub substitutions: Vec<SourceChange>,
    /// Block-local syntax ranges hidden by the formatted view.
    pub hidden: Vec<Range<usize>>,
}

impl SourceTextMap {
    /// Maps an absolute source position into the projected block.
    pub fn projected_offset(&self, offset: usize) -> Option<usize> {
        if offset < self.source.start || offset > self.source.end {
            return None;
        }
        let index = self
            .substitutions
            .partition_point(|edit| edit.old.end <= offset);
        if let Some(edit) = self.substitutions.get(index)
            && edit.old.contains(&offset)
        {
            return Some(edit.new.start);
        }
        let (source, projected) = index
            .checked_sub(1)
            .map(|previous| &self.substitutions[previous])
            .map_or((self.source.start, 0), |edit| (edit.old.end, edit.new.end));
        projected.checked_add(offset.checked_sub(source)?)
    }

    /// Maps a projected position back to its absolute source position.
    pub fn source_offset(&self, offset: usize) -> Option<usize> {
        let index = self
            .substitutions
            .partition_point(|edit| edit.new.end <= offset);
        if let Some(edit) = self.substitutions.get(index)
            && edit.new.contains(&offset)
        {
            return Some(edit.old.start);
        }
        let (source, projected) = index
            .checked_sub(1)
            .map(|previous| &self.substitutions[previous])
            .map_or((self.source.start, 0), |edit| (edit.old.end, edit.new.end));
        source
            .checked_add(offset.checked_sub(projected)?)
            .filter(|&offset| offset <= self.source.end)
    }

    #[cfg(feature = "gpui")]
    pub(crate) fn matches_text(&self, source: &str, projected: &str) -> bool {
        let mut source_end = self.source.start;
        let mut projected_end = 0;
        for edit in &self.substitutions {
            if edit.old.is_empty()
                || edit.new.is_empty()
                || edit.old.end > self.source.end
                || source.get(edit.old.clone()).is_none()
                || projected.get(edit.new.clone()).is_none()
                || source
                    .get(source_end..edit.old.start)
                    .is_none_or(|gap| Some(gap) != projected.get(projected_end..edit.new.start))
            {
                return false;
            }
            source_end = edit.old.end;
            projected_end = edit.new.end;
        }
        source
            .get(source_end..self.source.end)
            .is_some_and(|tail| Some(tail) == projected.get(projected_end..))
    }
}

/// Optional byte-level source mapping for in-place editing inside a projected block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SourceBlockMapping {
    /// Atomic or custom block edited through overlays/extension commands and
    /// [`SourcePresentation::serialize_block`].
    #[default]
    Opaque,
    /// Editable top-level inline block spanning one or more physical lines.
    Text(SourceTextMap),
    /// One map per text leaf of an interactive projected tree, in document order.
    ///
    /// Source ranges must be strictly separated and ordered, with the first and
    /// last endpoints matching the projected lines' outer endpoints. Unmapped
    /// bytes between leaves resolve to the following leaf's start.
    TextLeaves(Vec<SourceTextMap>),
    /// Fenced code block with opening language tag range and per-line body byte ranges.
    CodeBlock {
        /// Byte range of the language tag on the opening fence line (empty when omitted).
        language: Range<usize>,
        /// Byte range in [`SourceBuffer`] for each body line, matching the `\n`-separated
        /// lines of the projected code block's [`crate::model::inline::InlineContent`].
        body_lines: Vec<Range<usize>>,
        /// Line index of the closing fence, if present.
        closing_line: Option<usize>,
    },
    /// Pipe table with per-row, per-cell byte ranges in [`SourceBuffer`].
    Table {
        /// Physical line index of each table row (`row_lines[0]` is the header row).
        row_lines: Vec<usize>,
        /// Physical line index of the `| --- |` alignment separator line.
        separator_line: usize,
        /// Per-row, per-column cell byte mappings matching `TableBlock::rows`.
        cells: Vec<Vec<SourceTableCellMap>>,
    },
}

/// Native block projected over a range of physical source lines.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceBlockPresentation {
    /// Half-open physical line range covered by the projected block.
    pub lines: Range<usize>,
    /// The derived block. The editor assigns its own block identities.
    pub block: BlockNode,
    /// Whether the block stays interactive in place or collapses to raw lines on focus.
    pub interaction: SourceBlockInteraction,
    /// Optional byte-level mapping for in-place text editing inside the block.
    pub mapping: SourceBlockMapping,
}

/// A language-independent presentation extension. Results belong to the supplied revision.
/// Returning no presentation for a line leaves it as ordinary source text.
pub trait SourcePresentation {
    fn project(
        &mut self,
        source: &SourceBuffer,
        change: Option<&SourceChangeSet>,
    ) -> Vec<SourceLinePresentation>;

    /// Projects inline marks and native block previews. The default adapts line-only providers.
    fn project_rich(
        &mut self,
        source: &SourceBuffer,
        change: Option<&SourceChangeSet>,
    ) -> SourceRichPresentation {
        SourceRichPresentation {
            lines: self.project(source, change),
            ..Default::default()
        }
    }

    /// Translates a rich edit intent into a source patch, if the dialect supports it.
    /// Returning `None` leaves unsupported structural edits disabled in source mode.
    /// For paragraph and soft breaks, the formatted editor consults this before
    /// its literal-newline fallback. Raw source does not consult it for breaks.
    fn plan_edit(
        &mut self,
        _source: &SourceBuffer,
        _selection: Range<usize>,
        _command: &RichCommand,
    ) -> Option<Vec<SourceEdit>> {
        None
    }

    /// Serializes an updated projected block back into minimal [`SourceEdit`]s for `lines`.
    ///
    /// Called when an interactive block component (including third-party `BlockSpec`
    /// extensions) commits a rich edit transaction in source-preserving mode.
    fn serialize_block(
        &mut self,
        _source: &SourceBuffer,
        _lines: Range<usize>,
        _block: &BlockNode,
    ) -> Option<Vec<SourceEdit>> {
        None
    }
}

/// Parser callback turning a fenced Markdown block body into a projected [`BlockNode`].
pub type MarkdownFenceParser = Arc<dyn Fn(&str) -> Option<BlockNode> + Send + Sync>;

/// Serializer callback turning an updated projected [`BlockNode`] back into a fence body string.
pub type MarkdownFenceSerializer = Arc<dyn Fn(&BlockNode) -> Option<String> + Send + Sync>;

/// Extension-registered parser and serializer for a fenced Markdown block language.
#[derive(Clone)]
pub struct MarkdownFenceCodec {
    /// Fence info-string language identifier (matched ASCII case-insensitively).
    pub language: String,
    /// How the projected block behaves when clicked or focused.
    pub interaction: SourceBlockInteraction,
    /// Parses the raw fence body into a projected [`BlockNode`].
    pub parse: MarkdownFenceParser,
    /// Serializes an updated [`BlockNode`] back into the raw fence body text.
    pub serialize: MarkdownFenceSerializer,
}

impl std::fmt::Debug for MarkdownFenceCodec {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MarkdownFenceCodec")
            .field("language", &self.language)
            .field("interaction", &self.interaction)
            .finish_non_exhaustive()
    }
}

/// Built-in Markdown presentation for use with a source-backed document.
///
/// Uses hidden ghost tags for ATX heading prefixes and inline Markdown marks, while projecting
/// fenced blocks (code, Mermaid, equations, and custom fence codecs) and tables as interactive
/// rich blocks by default. Rendering Mermaid diagrams requires installing a Mermaid renderer in
/// the document view.
#[derive(Clone, Debug, Default)]
pub struct MarkdownSourcePresentation {
    pub config: crate::model::codec::MarkdownCodecConfig,
    /// Interaction mode for projected Markdown tables.
    pub table_interaction: SourceBlockInteraction,
    /// Interaction mode for projected fenced code blocks.
    pub code_block_interaction: SourceBlockInteraction,
    /// Interaction mode for built-in fenced rich blocks (Mermaid diagrams and math equations).
    pub fence_interaction: SourceBlockInteraction,
    /// Extension-registered fenced block codecs matched by info-string language.
    pub custom_fences: Vec<MarkdownFenceCodec>,
    /// Whether ordinary text is projected as Markdown paragraphs instead of physical lines.
    pub paragraph_mode: bool,
}

impl MarkdownSourcePresentation {
    /// Enables renderer-style paragraphs and Markdown break insertion in formatted mode.
    pub fn with_paragraph_mode(mut self, enabled: bool) -> Self {
        self.paragraph_mode = enabled;
        self
    }

    /// Sets how projected Markdown tables behave when clicked or focused.
    pub fn with_table_interaction(mut self, interaction: SourceBlockInteraction) -> Self {
        self.table_interaction = interaction;
        self
    }

    /// Sets how projected fenced code blocks behave when clicked or focused.
    pub fn with_code_block_interaction(mut self, interaction: SourceBlockInteraction) -> Self {
        self.code_block_interaction = interaction;
        self
    }

    /// Sets how built-in fenced rich blocks (Mermaid and equations) behave when clicked or focused.
    pub fn with_fence_interaction(mut self, interaction: SourceBlockInteraction) -> Self {
        self.fence_interaction = interaction;
        self
    }

    /// Registers a custom fenced block codec for third-party [`crate::model::block::BlockSpec`]
    /// extensions.
    pub fn with_fence_codec(mut self, codec: MarkdownFenceCodec) -> Self {
        self.custom_fences.push(codec);
        self
    }
}

impl SourcePresentation for MarkdownSourcePresentation {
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
        _change: Option<&SourceChangeSet>,
    ) -> SourceRichPresentation {
        crate::model::codec::project_markdown_source(source, self)
    }

    fn plan_edit(
        &mut self,
        source: &SourceBuffer,
        selection: Range<usize>,
        command: &RichCommand,
    ) -> Option<Vec<SourceEdit>> {
        crate::model::codec::plan_markdown_source_edit(source, selection, command, self)
    }

    fn serialize_block(
        &mut self,
        source: &SourceBuffer,
        lines: Range<usize>,
        block: &BlockNode,
    ) -> Option<Vec<SourceEdit>> {
        crate::model::codec::serialize_markdown_source_block(source, lines, block, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_preserving_transactions_round_trip_exact_bytes() {
        let original = "\u{feff}# T  \r\nname = \"é\"\nlast\rno final newline";
        let mut source = SourceBuffer::new(original.into());
        assert_eq!(source.text().as_bytes(), original.as_bytes());
        assert_eq!(source.line_break_at(0), "\r\n");
        assert_eq!(source.line_break_at(1), "\n");
        assert_eq!(source.line_break_at(2), "\r");
        let title = original.find('T').unwrap();
        let value = original.find('é').unwrap();
        let edit = source
            .apply(
                0,
                vec![
                    SourceEdit {
                        range: value..value + 'é'.len_utf8(),
                        text: "next".into(),
                    },
                    SourceEdit {
                        range: title - 1..title,
                        text: String::new(),
                    },
                ],
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            source.text(),
            "\u{feff}#T  \r\nname = \"next\"\nlast\rno final newline"
        );
        assert_eq!(
            edit.changes.map_offset(value, SourceBias::Before),
            Some(value - 1)
        );
        assert_eq!(
            edit.changes.map_offset(value, SourceBias::After),
            Some(value + 3)
        );
        assert_eq!(edit.changes.map_offset(value + 1, SourceBias::After), None);
        assert!(matches!(
            source.apply(0, Vec::new()),
            Err(SourceEditError::StaleRevision { .. })
        ));
        source.apply(1, edit.inverse).unwrap().unwrap();
        assert_eq!(source.text().as_bytes(), original.as_bytes());
        assert!(matches!(
            source.apply(
                2,
                vec![SourceEdit {
                    range: value + 1..value + 2,
                    text: "x".into()
                }]
            ),
            Err(SourceEditError::InvalidRange(_))
        ));
        assert_eq!(source.text().as_bytes(), original.as_bytes());
    }

    #[test]
    fn markdown_source_projects_interactive_blocks_and_extension_codecs() {
        use crate::model::block::{BlockId, BlockKind};
        use crate::model::extensions::mermaid::{MermaidData, MermaidSpec};
        use crate::model::inline::InlineContent;
        use crate::model::style::TextAlign;

        let text = "```rust\r\nlet a = 1;\r\n```\r\n\r\n\
            | Format | Preview |\r\n| --- | --- |\r\n| Markdown | **Rich** |\r\n\r\n\
            ```mermaid\r\nflowchart LR\r\nA --> B\r\n```\r\n\r\n\
            ```callout\r\nhello widget\r\n```";
        let mut source = SourceBuffer::new(text.into());
        let mut presentation =
            MarkdownSourcePresentation::default().with_fence_codec(MarkdownFenceCodec {
                language: "callout".into(),
                interaction: SourceBlockInteraction::Interactive,
                parse: Arc::new(|body| {
                    Some(BlockNode::new(
                        BlockId(0),
                        BlockKind::paragraph(InlineContent::plain(body)),
                        BlockStyle::default(),
                    ))
                }),
                serialize: Arc::new(|block| {
                    block
                        .kind
                        .inline_content()
                        .map(|content| content.text.clone())
                }),
            });

        let projected = presentation.project_rich(&source, None);
        assert_eq!(projected.blocks.len(), 4);
        assert!(
            projected
                .blocks
                .iter()
                .all(|block| block.interaction == SourceBlockInteraction::Interactive)
        );

        // Verify table cell byte mapping and inline ghost tags inside cells.
        let table = &projected.blocks[1];
        let SourceBlockMapping::Table { cells, .. } = &table.mapping else {
            panic!("expected table mapping");
        };
        assert_eq!(&source.text()[cells[0][0].range.clone()], "Format");
        assert_eq!(&source.text()[cells[1][1].range.clone()], "**Rich**");
        assert_eq!(cells[1][1].hidden, vec![0..2, 6..8]);

        // Verify table structural edit via plan_edit preserves CRLF and untouched cells.
        let cell_offset = cells[1][1].range.start;
        let edits = presentation
            .plan_edit(
                &source,
                cell_offset..cell_offset,
                &RichCommand::SetTextAlign(TextAlign::Right),
            )
            .expect("align column");
        source.apply(0, edits).unwrap().unwrap();
        assert!(source.text().contains("| --- | ---: |\r\n"));

        // Verify Mermaid serialize_block preserves CRLF and fences.
        let projected = presentation.project_rich(&source, None);
        let mermaid = &projected.blocks[2];
        let updated_mermaid = BlockNode::new(
            BlockId(0),
            BlockKind::leaf::<MermaidSpec>(MermaidData::new("graph TD\nX --> Y")),
            BlockStyle::default(),
        );
        let edits = presentation
            .serialize_block(&source, mermaid.lines.clone(), &updated_mermaid)
            .expect("serialize mermaid");
        source.apply(1, edits).unwrap().unwrap();
        assert!(
            source
                .text()
                .contains("```mermaid\r\ngraph TD\r\nX --> Y\r\n```\r\n")
        );

        // Verify custom extension fence codec round-trips via serialize_block.
        let projected = presentation.project_rich(&source, None);
        let custom = &projected.blocks[3];
        let updated_custom = BlockNode::new(
            BlockId(0),
            BlockKind::paragraph(InlineContent::plain("updated widget")),
            BlockStyle::default(),
        );
        let edits = presentation
            .serialize_block(&source, custom.lines.clone(), &updated_custom)
            .expect("serialize custom fence");
        source.apply(2, edits).unwrap().unwrap();
        assert!(
            source
                .text()
                .ends_with("```callout\r\nupdated widget\r\n```")
        );

        // Verify interaction mode is configurable per block category.
        let collapsed = MarkdownSourcePresentation::default()
            .with_table_interaction(SourceBlockInteraction::CollapseOnFocus);
        assert_eq!(
            collapsed.table_interaction,
            SourceBlockInteraction::CollapseOnFocus
        );
    }
}
