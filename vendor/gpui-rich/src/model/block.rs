//! Hierarchical [`Document`] and [`BlockNode`] tree, [`BlockKind`] structural shapes,
//! typed [`BlockSpec`] contracts, and table/grid structures.

use crate::model::components::{PLACEHOLDER_KIND, PlaceholderKind};
use crate::model::inline::{ChipKind, InlineContent, InlineObject};
use crate::model::payload::{CustomData, CustomPayload};
use crate::model::selection::{DocPos, PathSegment};
use crate::model::style::{
    BlockStyle, BlockWidth, DocumentLayoutConfig, Edges, RgbaColor, SharedStr, StyleId, StyleSheet,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Structural shape of a [`BlockKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockShapeKind {
    Leaf,
    Text,
    Container,
    Grid,
}

impl fmt::Display for BlockShapeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Leaf => formatter.write_str("leaf"),
            Self::Text => formatter.write_str("text"),
            Self::Container => formatter.write_str("container"),
            Self::Grid => formatter.write_str("grid"),
        }
    }
}

mod block_shape_sealed {
    pub trait Sealed {}
}

/// Sealed trait identifying one of the four structural shapes supported by [`BlockKind`].
pub trait BlockShape: block_shape_sealed::Sealed + 'static {
    const KIND: BlockShapeKind;
}

/// Marker types implementing [`BlockShape`] for [`BlockSpec::Shape`].
pub mod block_shape {
    use super::{BlockShape, BlockShapeKind, block_shape_sealed};

    /// Atomic non-text leaf block shape (`BlockKind::Leaf`).
    pub struct Leaf;
    /// Editable inline text block shape (`BlockKind::Text`).
    pub struct Text;
    /// Vertical child-block container shape (`BlockKind::Container`).
    pub struct Container;
    /// Table/grid container shape (`BlockKind::Grid`).
    pub struct Grid;

    impl block_shape_sealed::Sealed for Leaf {}
    impl block_shape_sealed::Sealed for Text {}
    impl block_shape_sealed::Sealed for Container {}
    impl block_shape_sealed::Sealed for Grid {}

    impl BlockShape for Leaf {
        const KIND: BlockShapeKind = BlockShapeKind::Leaf;
    }

    impl BlockShape for Text {
        const KIND: BlockShapeKind = BlockShapeKind::Text;
    }

    impl BlockShape for Container {
        const KIND: BlockShapeKind = BlockShapeKind::Container;
    }

    impl BlockShape for Grid {
        const KIND: BlockShapeKind = BlockShapeKind::Grid;
    }
}

/// Error returned by checked node payload reads such as [`BlockKind::read_data`] and
/// [`crate::model::inline::InlineObject::read_data`].
///
/// Distinguishes a node having another kind or shape from a node matching the specification
/// whose payload cannot be decoded into the expected Rust type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeDataError {
    /// The node carries a different semantic kind identifier than the requested specification.
    KindMismatch {
        expected: &'static str,
        actual: String,
    },
    /// The block matches `kind` but has a different structural [`BlockShapeKind`].
    ShapeMismatch {
        kind: &'static str,
        expected: BlockShapeKind,
        actual: BlockShapeKind,
    },
    /// The node matches the specification's kind and shape, but its payload is invalid or incompatible.
    InvalidData { kind: &'static str, message: String },
}

impl fmt::Display for NodeDataError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KindMismatch { expected, actual } => {
                write!(
                    formatter,
                    "expected node kind '{expected}', found '{actual}'"
                )
            }
            Self::ShapeMismatch {
                kind,
                expected,
                actual,
            } => write!(
                formatter,
                "node kind '{kind}' expected {expected} shape, found {actual}"
            ),
            Self::InvalidData { kind, message } => {
                write!(
                    formatter,
                    "invalid payload for node kind '{kind}': {message}"
                )
            }
        }
    }
}

impl std::error::Error for NodeDataError {}

/// GPUI-free specification binding a custom block kind identifier to its structural [`BlockShape`]
/// and typed payload [`Self::Data`].
///
/// Constructors on [`BlockKind`] and [`Document`] enforce `Self::Shape` at compile time, while
/// [`BlockKind::read_data`] validates heterogeneous or deserialized nodes at runtime.
///
/// # Example
/// ```rust
/// use gpui_rich::model::block::{BlockKind, BlockSpec, block_shape};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// struct CalloutData {
///     title: String,
/// }
///
/// struct CalloutSpec;
/// impl BlockSpec for CalloutSpec {
///     const KIND: &'static str = "callout";
///     type Shape = block_shape::Container;
///     type Data = CalloutData;
/// }
///
/// let kind = BlockKind::container::<CalloutSpec>(
///     CalloutData { title: "Note".into() },
///     Vec::new(),
/// );
/// assert_eq!(kind.read_data::<CalloutSpec>().unwrap().title, "Note");
/// ```
///
/// Passing the wrong shape or payload type fails at compile time:
/// ```compile_fail
/// use gpui_rich::model::block::{BlockKind, BlockSpec, block_shape};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// struct CalloutData {
///     title: String,
/// }
///
/// struct CalloutSpec;
/// impl BlockSpec for CalloutSpec {
///     const KIND: &'static str = "callout";
///     type Shape = block_shape::Container;
///     type Data = CalloutData;
/// }
///
/// // Container spec cannot be constructed as a Leaf block.
/// let _ = BlockKind::leaf::<CalloutSpec>(CalloutData { title: "Note".into() });
/// ```
///
/// ```compile_fail
/// use gpui_rich::model::block::{BlockKind, BlockSpec, block_shape};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// struct CalloutData {
///     title: String,
/// }
///
/// struct CalloutSpec;
/// impl BlockSpec for CalloutSpec {
///     const KIND: &'static str = "callout";
///     type Shape = block_shape::Container;
///     type Data = CalloutData;
/// }
///
/// // Wrong payload type cannot be passed to CalloutSpec constructor.
/// let _ = BlockKind::container::<CalloutSpec>("not callout data", Vec::new());
/// ```
pub trait BlockSpec: 'static {
    /// Stable persisted kind identifier stored in [`BlockKind`].
    const KIND: &'static str;
    /// Sealed structural shape required for this block kind.
    type Shape: BlockShape;
    /// Typed payload persisted as JSON and borrowed directly when stored in memory.
    type Data: CustomData + Clone + DeserializeOwned + 'static;
}

/// Built-in semantic kind identifiers for [`BlockKind`].
pub mod block_kinds {
    /// Standard body paragraph (`BlockKind::Text`).
    pub const PARAGRAPH: &str = "paragraph";
    /// Section heading (`BlockKind::Text`, metadata [`super::HeadingData`]).
    pub const HEADING: &str = "heading";
    /// Bullet, ordered, or checklist item (`BlockKind::Text`, metadata [`super::ListItemData`]).
    pub const LIST_ITEM: &str = "list_item";
    /// Fenced or indented code block (`BlockKind::Text`, metadata [`super::CodeBlockData`]).
    pub const CODE_BLOCK: &str = "code_block";
    /// Quoted child-block container (`BlockKind::Container`).
    pub const BLOCKQUOTE: &str = "blockquote";
    /// Multi-row, multi-column table (`BlockKind::Grid`).
    pub const TABLE: &str = "table";
    /// Thematic horizontal divider (`BlockKind::Leaf`).
    pub const HORIZONTAL_RULE: &str = "horizontal_rule";
}

/// Built-in typed metadata for [`block_kinds::HEADING`] text blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HeadingData {
    pub level: u8,
    pub collapsed: bool,
}

impl HeadingData {
    /// Creates heading metadata for `level` and collapse state.
    pub const fn new(level: u8, collapsed: bool) -> Self {
        Self { level, collapsed }
    }
}

/// Built-in typed metadata for [`block_kinds::LIST_ITEM`] text blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ListItemData {
    pub list_id: ListId,
    pub kind: ListKind,
    pub indent_level: u8,
    pub checked: Option<bool>,
}

impl ListItemData {
    /// Creates list item metadata.
    pub const fn new(
        list_id: ListId,
        kind: ListKind,
        indent_level: u8,
        checked: Option<bool>,
    ) -> Self {
        Self {
            list_id,
            kind,
            indent_level,
            checked,
        }
    }
}

/// Built-in typed metadata for [`block_kinds::CODE_BLOCK`] text blocks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CodeBlockData {
    pub language: Option<String>,
}

impl CodeBlockData {
    /// Creates code block metadata with an optional language tag.
    pub fn new(language: Option<String>) -> Self {
        Self { language }
    }
}

/// Stable, monotonically allocated identifier for a [`BlockNode`] or [`TableCell`] within a [`Document`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BlockId(pub u64);

/// Identifies a block list within the document tree (top-level or nested inside a container).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ContainerTarget {
    /// Top-level `Document::blocks`.
    Root,
    /// Children of any [`BlockKind::Container`] (blockquote or custom container) with the given [`BlockId`].
    Container(BlockId),
    /// Children of a specific cell inside a [`BlockKind::Grid`].
    TableCell {
        table_id: BlockId,
        row: usize,
        col: usize,
    },
}

/// Identifier grouping contiguous list items that share numbering state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ListId(pub u64);

/// Numbering format for [`ListKind::Ordered`] lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberStyle {
    Decimal,
    LowerAlpha,
    LowerRoman,
}

/// Marker style for a [`block_kinds::LIST_ITEM`] block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListKind {
    Bullet,
    Ordered(NumberStyle),
    Checklist,
}

/// Width sizing strategy for a column inside a [`TableBlock`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ColumnSpec {
    FixedPt(f32),
    Ratio(f32),
    Auto,
}

/// Stroke width and color for borders rendered around a [`TableBlock`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableBorderStyle {
    pub width_pt: f32,
    pub color: RgbaColor,
}

impl Default for TableBorderStyle {
    fn default() -> Self {
        Self {
            width_pt: 0.75,
            color: RgbaColor::rgb(0xd0, 0xd7, 0xde),
        }
    }
}

/// Vertical content alignment inside a [`TableCell`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CellVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// A single cell inside a [`TableRow`], containing one or more child [`BlockNode`]s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableCell {
    pub id: BlockId,
    pub colspan: u16,
    pub rowspan: u16,
    pub background: Option<RgbaColor>,
    pub padding_pt: Edges,
    pub valign: CellVAlign,
    pub blocks: Vec<BlockNode>,
}

impl TableCell {
    pub fn simple(id: BlockId, blocks: Vec<BlockNode>) -> Self {
        Self {
            id,
            colspan: 1,
            rowspan: 1,
            background: None,
            padding_pt: Edges::xy(8.0, 6.0),
            valign: CellVAlign::Top,
            blocks,
        }
    }
}

/// A horizontal row of [`TableCell`]s inside a [`TableBlock`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableRow {
    pub is_header: bool,
    pub cells: Vec<TableCell>,
}

/// Grid payload storing column specifications, rows, and border styling for a table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableBlock {
    pub columns: Vec<ColumnSpec>,
    /// Advisory semantics keyed by visual column; paste and typing are never rejected.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub column_kinds: BTreeMap<usize, PlaceholderKind>,
    pub rows: Vec<TableRow>,
    pub border_style: TableBorderStyle,
}

/// Visual grid placement for one cell inside a [`TableBlock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableCellPlacement {
    pub row_index: usize,
    pub cell_index: usize,
    pub visual_col: usize,
    pub colspan: usize,
    pub rowspan: usize,
}

impl TableBlock {
    /// Returns the typed columns whose nonempty body cell does not match the expected chip kind.
    pub fn cell_column_mismatches(&self, row: usize, visual_col: usize) -> Vec<usize> {
        if self.column_kinds.is_empty() {
            return Vec::new();
        }
        let (_, placements, occupancy) = self.resolve_grid();
        let Some(placement) = occupancy
            .get(row)
            .and_then(|slots| slots.get(visual_col))
            .and_then(|slot| slot.and_then(|index| placements.get(index)))
        else {
            return Vec::new();
        };
        let row = &self.rows[placement.row_index];
        if row.is_header {
            return Vec::new();
        }
        let cell = &row.cells[placement.cell_index];
        let mut actual = None;
        let mut mixed = false;
        for block in &cell.blocks {
            let Some(content) = block.kind.inline_content() else {
                mixed = true;
                break;
            };
            if content.text.trim().is_empty() {
                continue;
            }
            let [entry] = content.objects.as_slice() else {
                mixed = true;
                break;
            };
            if content.text.trim() != "\u{fffc}" || actual.is_some() {
                mixed = true;
                break;
            }
            actual = match &entry.object {
                InlineObject::Custom { kind, data } if kind.as_ref() == PLACEHOLDER_KIND => {
                    data.as_json().ok().and_then(|json| {
                        json.get("kind")
                            .and_then(serde_json::Value::as_str)
                            .and_then(PlaceholderKind::from_name)
                    })
                }
                InlineObject::SmartChip {
                    kind: ChipKind::Date,
                    ..
                } => Some(PlaceholderKind::Date),
                InlineObject::SmartChip {
                    kind: ChipKind::Person,
                    ..
                } => Some(PlaceholderKind::Person),
                InlineObject::SmartChip {
                    kind: ChipKind::Document,
                    ..
                } => Some(PlaceholderKind::File),
                _ => None,
            };
            if actual.is_none() {
                mixed = true;
                break;
            }
        }
        if actual.is_none() && !mixed {
            return Vec::new();
        }
        self.column_kinds
            .range(placement.visual_col..placement.visual_col + placement.colspan)
            .filter_map(|(&column, &expected)| {
                (mixed || actual != Some(expected)).then_some(column)
            })
            .collect()
    }

    /// Returns the number of visual grid columns spanned by this table.
    pub fn grid_col_count(&self) -> usize {
        let row_count = self.rows.len();
        let mut occupied: Vec<Vec<bool>> = Vec::with_capacity(row_count);
        let mut max_cols = self.columns.len();

        for (row_index, row) in self.rows.iter().enumerate() {
            if occupied.len() <= row_index {
                occupied.push(Vec::new());
            }
            let mut visual_col = 0usize;
            for cell in &row.cells {
                while occupied
                    .get(row_index)
                    .and_then(|slots| slots.get(visual_col))
                    .copied()
                    .unwrap_or(false)
                {
                    visual_col += 1;
                }
                let colspan = cell.colspan.max(1) as usize;
                let rowspan =
                    (cell.rowspan.max(1) as usize).min(row_count.saturating_sub(row_index));
                let end_col = visual_col + colspan;
                max_cols = max_cols.max(end_col);
                for span_row in row_index..(row_index + rowspan) {
                    while occupied.len() <= span_row {
                        occupied.push(Vec::new());
                    }
                    if occupied[span_row].len() < end_col {
                        occupied[span_row].resize(end_col, false);
                    }
                    for slot in &mut occupied[span_row][visual_col..end_col] {
                        *slot = true;
                    }
                }
                visual_col = end_col;
            }
        }
        max_cols.max(1)
    }

    /// Computes visual grid placements for every stored [`TableCell`] and an occupancy matrix
    /// mapping `(row, visual_col)` to the index into the returned placements vector.
    pub fn resolve_grid(&self) -> (usize, Vec<TableCellPlacement>, Vec<Vec<Option<usize>>>) {
        let row_count = self.rows.len();
        let col_count = self.grid_col_count();
        let mut occupancy = vec![vec![None; col_count]; row_count];
        let mut placements = Vec::new();

        for (row_index, row) in self.rows.iter().enumerate() {
            let mut visual_col = 0usize;
            for (cell_index, cell) in row.cells.iter().enumerate() {
                while visual_col < col_count && occupancy[row_index][visual_col].is_some() {
                    visual_col += 1;
                }
                if visual_col >= col_count {
                    break;
                }
                let colspan = (cell.colspan.max(1) as usize).min(col_count - visual_col);
                let rowspan = (cell.rowspan.max(1) as usize).min(row_count - row_index);
                let placement_index = placements.len();
                placements.push(TableCellPlacement {
                    row_index,
                    cell_index,
                    visual_col,
                    colspan,
                    rowspan,
                });
                for row_slots in occupancy.iter_mut().skip(row_index).take(rowspan) {
                    for slot in row_slots.iter_mut().skip(visual_col).take(colspan) {
                        *slot = Some(placement_index);
                    }
                }
                visual_col += colspan;
            }
        }

        (col_count, placements, occupancy)
    }

    /// Returns the [`TableCellPlacement`] for the stored `(row_index, cell_index)` cell.
    pub fn placement_for_stored_cell(
        &self,
        row_index: usize,
        cell_index: usize,
    ) -> Option<TableCellPlacement> {
        let (_, placements, _) = self.resolve_grid();
        placements.into_iter().find(|placement| {
            placement.row_index == row_index && placement.cell_index == cell_index
        })
    }
}

/// Visual arrangement of the fixed text children in a custom container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditableSlotLayout {
    Stack,
    /// Equal-width columns in document order. Narrow containers fall back to a stack.
    SideBySide,
}

/// Names indexed by direct child order, independent of block IDs and visual placement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditableSlots {
    layout: EditableSlotLayout,
    names: Vec<SharedStr>,
}

impl EditableSlots {
    pub const fn layout(&self) -> EditableSlotLayout {
        self.layout
    }

    pub fn names(&self) -> &[SharedStr] {
        &self.names
    }

    pub(crate) fn matches_children(&self, children: &[BlockNode]) -> bool {
        self.valid_names(children.len())
            && children
                .iter()
                .all(|child| child.kind.inline_content().is_some())
    }

    pub(crate) fn valid_names(&self, count: usize) -> bool {
        count > 0
            && self.names.len() == count
            && self
                .names
                .iter()
                .enumerate()
                .all(|(index, name)| !name.trim().is_empty() && !self.names[..index].contains(name))
    }
}

/// Structural block shape with an open semantic `kind` identifier and typed [`CustomPayload`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BlockKind {
    /// Text-bearing leaf block (paragraphs, headings, list items, code blocks, and custom text blocks).
    Text {
        kind: SharedStr,
        #[serde(default)]
        data: CustomPayload,
        content: InlineContent,
    },
    /// Vertical container of editable child blocks (blockquotes, callouts, toggles, admonitions).
    Container {
        kind: SharedStr,
        #[serde(default)]
        data: CustomPayload,
        children: Vec<BlockNode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        editable_slots: Option<EditableSlots>,
    },
    /// Two-dimensional table/grid container.
    Grid {
        kind: SharedStr,
        #[serde(default)]
        data: CustomPayload,
        table: TableBlock,
    },
    /// Atomic non-text leaf block (horizontal rules, embeds, charts, custom widgets).
    Leaf {
        kind: SharedStr,
        #[serde(default)]
        data: CustomPayload,
    },
}

impl BlockKind {
    pub fn paragraph(content: InlineContent) -> Self {
        Self::Text {
            kind: Arc::from(block_kinds::PARAGRAPH),
            data: CustomPayload::empty(),
            content,
        }
    }

    pub fn heading(level: u8, collapsed: bool, content: InlineContent) -> Self {
        Self::Text {
            kind: Arc::from(block_kinds::HEADING),
            data: CustomPayload::typed(HeadingData {
                level: level.clamp(1, 6),
                collapsed,
            }),
            content,
        }
    }

    pub fn list_item(
        list_id: ListId,
        kind: ListKind,
        indent_level: u8,
        checked: Option<bool>,
        content: InlineContent,
    ) -> Self {
        Self::Text {
            kind: Arc::from(block_kinds::LIST_ITEM),
            data: CustomPayload::typed(ListItemData {
                list_id,
                kind,
                indent_level,
                checked,
            }),
            content,
        }
    }

    pub fn code_block(language: Option<String>, content: InlineContent) -> Self {
        Self::Text {
            kind: Arc::from(block_kinds::CODE_BLOCK),
            data: CustomPayload::typed(CodeBlockData { language }),
            content,
        }
    }

    pub fn blockquote(children: Vec<BlockNode>) -> Self {
        Self::Container {
            kind: Arc::from(block_kinds::BLOCKQUOTE),
            data: CustomPayload::empty(),
            children,
            editable_slots: None,
        }
    }

    pub fn table(table: TableBlock) -> Self {
        Self::Grid {
            kind: Arc::from(block_kinds::TABLE),
            data: CustomPayload::empty(),
            table,
        }
    }

    pub fn horizontal_rule() -> Self {
        Self::Leaf {
            kind: Arc::from(block_kinds::HORIZONTAL_RULE),
            data: CustomPayload::empty(),
        }
    }

    /// Constructs a custom text block bound to [`BlockSpec`] `S`.
    pub fn text<S: BlockSpec<Shape = block_shape::Text>>(
        data: S::Data,
        content: InlineContent,
    ) -> Self {
        Self::Text {
            kind: Arc::from(S::KIND),
            data: CustomPayload::typed(data),
            content,
        }
    }

    /// Constructs a custom container block bound to [`BlockSpec`] `S`.
    pub fn container<S: BlockSpec<Shape = block_shape::Container>>(
        data: S::Data,
        children: Vec<BlockNode>,
    ) -> Self {
        Self::Container {
            kind: Arc::from(S::KIND),
            data: CustomPayload::typed(data),
            children,
            editable_slots: None,
        }
    }

    /// Constructs a custom container with required, named native text slots.
    ///
    /// Each slot is one editable text block. Enter inserts a line break; structural edits cannot
    /// split, remove, reorder, or replace individual slots with non-text blocks. The container
    /// can still be copied, moved, or deleted as a whole.
    ///
    /// Returns `None` for no slots, blank or duplicate names, or non-text children.
    pub fn slotted_container<S: BlockSpec<Shape = block_shape::Container>>(
        data: S::Data,
        layout: EditableSlotLayout,
        slots: Vec<(SharedStr, BlockNode)>,
    ) -> Option<Self> {
        let (names, children): (Vec<_>, Vec<_>) = slots.into_iter().unzip();
        let editable_slots = EditableSlots { layout, names };
        if !editable_slots.matches_children(&children) {
            return None;
        }
        Some(Self::Container {
            kind: Arc::from(S::KIND),
            data: CustomPayload::typed(data),
            children,
            editable_slots: Some(editable_slots),
        })
    }

    /// Returns the fixed slot schema, if this is a slotted container.
    pub fn editable_slots(&self) -> Option<&EditableSlots> {
        match self {
            Self::Container { editable_slots, .. } => editable_slots.as_ref(),
            _ => None,
        }
    }

    /// Finds a native text child by its slot name.
    pub fn editable_slot(&self, name: &str) -> Option<&BlockNode> {
        let index = self
            .editable_slots()?
            .names()
            .iter()
            .position(|slot| slot.as_ref() == name)?;
        self.children()?.get(index)
    }

    /// Constructs a custom grid block bound to [`BlockSpec`] `S`.
    pub fn grid<S: BlockSpec<Shape = block_shape::Grid>>(data: S::Data, table: TableBlock) -> Self {
        Self::Grid {
            kind: Arc::from(S::KIND),
            data: CustomPayload::typed(data),
            table,
        }
    }

    /// Constructs a custom leaf block bound to [`BlockSpec`] `S`.
    pub fn leaf<S: BlockSpec<Shape = block_shape::Leaf>>(data: S::Data) -> Self {
        Self::Leaf {
            kind: Arc::from(S::KIND),
            data: CustomPayload::typed(data),
        }
    }

    pub(crate) fn raw_text(
        kind: impl Into<SharedStr>,
        data: CustomPayload,
        content: InlineContent,
    ) -> Self {
        Self::Text {
            kind: kind.into(),
            data,
            content,
        }
    }

    pub(crate) fn raw_container(
        kind: impl Into<SharedStr>,
        data: CustomPayload,
        children: Vec<BlockNode>,
    ) -> Self {
        Self::Container {
            kind: kind.into(),
            data,
            children,
            editable_slots: None,
        }
    }

    pub(crate) fn raw_grid(
        kind: impl Into<SharedStr>,
        data: CustomPayload,
        table: TableBlock,
    ) -> Self {
        Self::Grid {
            kind: kind.into(),
            data,
            table,
        }
    }

    pub(crate) fn raw_leaf(kind: impl Into<SharedStr>, data: CustomPayload) -> Self {
        Self::Leaf {
            kind: kind.into(),
            data,
        }
    }

    /// Returns the structural [`BlockShapeKind`] of this block.
    pub const fn shape_kind(&self) -> BlockShapeKind {
        match self {
            Self::Text { .. } => BlockShapeKind::Text,
            Self::Container { .. } => BlockShapeKind::Container,
            Self::Grid { .. } => BlockShapeKind::Grid,
            Self::Leaf { .. } => BlockShapeKind::Leaf,
        }
    }

    /// Performs a checked read of this block's payload against [`BlockSpec`] `S`.
    ///
    /// Distinguishes a wrong kind or shape from a corrupt or incompatible payload.
    pub fn read_data<S: BlockSpec>(&self) -> Result<Cow<'_, S::Data>, NodeDataError> {
        let actual_kind = self.semantic_kind();
        if actual_kind != S::KIND {
            return Err(NodeDataError::KindMismatch {
                expected: S::KIND,
                actual: actual_kind.to_owned(),
            });
        }
        let actual_shape = self.shape_kind();
        if actual_shape != S::Shape::KIND {
            return Err(NodeDataError::ShapeMismatch {
                kind: S::KIND,
                expected: S::Shape::KIND,
                actual: actual_shape,
            });
        }
        self.data()
            .try_as_typed::<S::Data>()
            .map_err(|error| NodeDataError::InvalidData {
                kind: S::KIND,
                message: error.to_string(),
            })
    }

    pub fn semantic_kind(&self) -> &str {
        match self {
            Self::Text { kind, .. }
            | Self::Container { kind, .. }
            | Self::Grid { kind, .. }
            | Self::Leaf { kind, .. } => kind.as_ref(),
        }
    }

    pub fn data(&self) -> &CustomPayload {
        match self {
            Self::Text { data, .. }
            | Self::Container { data, .. }
            | Self::Grid { data, .. }
            | Self::Leaf { data, .. } => data,
        }
    }

    pub fn data_mut(&mut self) -> &mut CustomPayload {
        match self {
            Self::Text { data, .. }
            | Self::Container { data, .. }
            | Self::Grid { data, .. }
            | Self::Leaf { data, .. } => data,
        }
    }

    pub fn inline_content(&self) -> Option<&InlineContent> {
        match self {
            Self::Text { content, .. } => Some(content),
            Self::Container { .. } | Self::Grid { .. } | Self::Leaf { .. } => None,
        }
    }

    pub fn inline_content_mut(&mut self) -> Option<&mut InlineContent> {
        match self {
            Self::Text { content, .. } => Some(content),
            Self::Container { .. } | Self::Grid { .. } | Self::Leaf { .. } => None,
        }
    }

    pub fn children(&self) -> Option<&[BlockNode]> {
        match self {
            Self::Container { children, .. } => Some(children),
            Self::Text { .. } | Self::Grid { .. } | Self::Leaf { .. } => None,
        }
    }

    pub fn children_mut(&mut self) -> Option<&mut Vec<BlockNode>> {
        match self {
            Self::Container { children, .. } => Some(children),
            Self::Text { .. } | Self::Grid { .. } | Self::Leaf { .. } => None,
        }
    }

    pub fn table_block(&self) -> Option<&TableBlock> {
        match self {
            Self::Grid { table, .. } => Some(table),
            Self::Text { .. } | Self::Container { .. } | Self::Leaf { .. } => None,
        }
    }

    pub fn table_block_mut(&mut self) -> Option<&mut TableBlock> {
        match self {
            Self::Grid { table, .. } => Some(table),
            Self::Text { .. } | Self::Container { .. } | Self::Leaf { .. } => None,
        }
    }

    pub fn is_paragraph(&self) -> bool {
        matches!(self, Self::Text { kind, .. } if kind.as_ref() == block_kinds::PARAGRAPH)
    }

    pub fn is_blockquote(&self) -> bool {
        matches!(self, Self::Container { kind, .. } if kind.as_ref() == block_kinds::BLOCKQUOTE)
    }

    pub fn is_horizontal_rule(&self) -> bool {
        matches!(self, Self::Leaf { kind, .. } if kind.as_ref() == block_kinds::HORIZONTAL_RULE)
    }

    pub fn is_builtin_table(&self) -> bool {
        matches!(self, Self::Grid { kind, .. } if kind.as_ref() == block_kinds::TABLE)
    }

    pub fn heading_data(&self) -> Option<HeadingData> {
        match self {
            Self::Text { kind, data, .. } if kind.as_ref() == block_kinds::HEADING => {
                data.as_typed::<HeadingData>().map(|value| *value)
            }
            _ => None,
        }
    }

    pub fn list_item_data(&self) -> Option<ListItemData> {
        match self {
            Self::Text { kind, data, .. } if kind.as_ref() == block_kinds::LIST_ITEM => {
                data.as_typed::<ListItemData>().map(|value| *value)
            }
            _ => None,
        }
    }

    pub fn code_block_data(&self) -> Option<Cow<'_, CodeBlockData>> {
        match self {
            Self::Text { kind, data, .. } if kind.as_ref() == block_kinds::CODE_BLOCK => {
                data.as_typed::<CodeBlockData>()
            }
            _ => None,
        }
    }
}

/// A single node in the [`Document`] block tree with a stable [`BlockId`] and revision `version`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockNode {
    pub(crate) id: BlockId,
    pub(crate) version: u64,
    pub(crate) width_mode: BlockWidth,
    pub(crate) kind: BlockKind,
    pub(crate) style: BlockStyle,
}

impl BlockNode {
    pub fn new(id: BlockId, kind: BlockKind, style: BlockStyle) -> Self {
        Self {
            id,
            version: 1,
            width_mode: BlockWidth::Column,
            kind,
            style,
        }
    }

    /// Returns this block's stable identifier.
    pub const fn id(&self) -> BlockId {
        self.id
    }

    /// Returns this block's monotonic revision counter.
    pub const fn version(&self) -> u64 {
        self.version
    }

    /// Returns this block's horizontal width mode.
    pub const fn width_mode(&self) -> BlockWidth {
        self.width_mode
    }

    /// Borrows this block's structural and semantic kind.
    pub fn kind(&self) -> &BlockKind {
        &self.kind
    }

    /// Borrows this block's paragraph-level style.
    pub fn style(&self) -> &BlockStyle {
        &self.style
    }

    pub fn with_width_mode(mut self, mode: BlockWidth) -> Self {
        self.width_mode = mode;
        self
    }

    /// Updates this block's horizontal width mode and increments its revision version.
    pub fn set_width_mode(&mut self, mode: BlockWidth) {
        self.width_mode = mode;
        self.bump_version();
    }

    /// Replaces this block's paragraph-level style and increments its revision version.
    pub fn set_style(&mut self, style: BlockStyle) {
        self.style = style;
        self.bump_version();
    }

    /// Returns a mutable reference to this block's style and increments its revision version.
    pub fn style_mut(&mut self) -> &mut BlockStyle {
        self.bump_version();
        &mut self.style
    }

    /// Returns a mutable reference to this block's kind and increments its revision version.
    pub fn kind_mut(&mut self) -> &mut BlockKind {
        self.bump_version();
        &mut self.kind
    }

    pub fn bump_version(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    /// Performs a checked read of this block's payload against [`BlockSpec`] `S`.
    pub fn read_data<S: BlockSpec>(&self) -> Result<Cow<'_, S::Data>, NodeDataError> {
        self.kind.read_data::<S>()
    }
}

/// Root rich text document holding top-level blocks, layout configuration, styles, anchors, and components.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub config: DocumentLayoutConfig,
    pub stylesheet: StyleSheet,
    pub(crate) blocks: Vec<BlockNode>,
    #[serde(default)]
    pub(crate) anchors: crate::model::anchors::AnchorStore,
    #[serde(default)]
    pub(crate) components: crate::model::components::ComponentStore,
    #[serde(default)]
    pub(crate) ordered_lists: crate::model::edit::structure::OrderedListState,
    next_block_id: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            config: DocumentLayoutConfig::default(),
            stylesheet: StyleSheet::default(),
            blocks: Vec::new(),
            anchors: crate::model::anchors::AnchorStore::default(),
            components: crate::model::components::ComponentStore::default(),
            ordered_lists: crate::model::edit::structure::OrderedListState::default(),
            next_block_id: 1,
        }
    }

    pub fn alloc_block_id(&mut self) -> BlockId {
        let id = BlockId(self.next_block_id);
        self.next_block_id += 1;
        id
    }

    /// Returns the next unused raw block ID counter without mutating the document.
    pub fn peek_next_block_id(&self) -> u64 {
        self.next_block_id
    }

    /// Advances the internal block ID counter so future allocations do not collide with reserved IDs.
    pub fn reserve_block_ids_up_to(&mut self, next_block_id: u64) {
        self.next_block_id = self.next_block_id.max(next_block_id);
    }

    pub(crate) fn advance_next_block_id_for_node(&mut self, block: &BlockNode) {
        let max_id = max_block_id_in_node(block);
        self.next_block_id = self.next_block_id.max(max_id.saturating_add(1));
    }

    pub fn push_block(&mut self, block: BlockNode) -> BlockId {
        let id = block.id;
        self.advance_next_block_id_for_node(&block);
        if crate::model::anchors::is_footnote_body(&block) {
            self.blocks.push(block);
        } else {
            self.blocks.insert(self.content_end_index(), block);
        }
        id
    }

    /// Appends multiple blocks in order while preserving block ID and footnote ordering invariants.
    pub fn extend_blocks(&mut self, blocks: impl IntoIterator<Item = BlockNode>) {
        for block in blocks {
            self.push_block(block);
        }
    }

    /// Returns the top-level block list in document order.
    pub fn blocks(&self) -> &[BlockNode] {
        &self.blocks
    }

    /// Borrows this document's durable anchor store (bookmarks and footnote bodies).
    pub fn anchors(&self) -> &crate::model::anchors::AnchorStore {
        &self.anchors
    }

    /// Returns a mutable reference to this document's durable anchor store.
    pub fn anchors_mut(&mut self) -> &mut crate::model::anchors::AnchorStore {
        &mut self.anchors
    }

    /// Borrows this document's component store (dropdowns, variables, building blocks).
    pub fn components(&self) -> &crate::model::components::ComponentStore {
        &self.components
    }

    /// Returns a mutable reference to this document's component store.
    pub fn components_mut(&mut self) -> &mut crate::model::components::ComponentStore {
        &mut self.components
    }

    pub fn add_paragraph(&mut self, content: InlineContent, style: BlockStyle) -> BlockId {
        let id = self.alloc_block_id();
        self.push_block(BlockNode::new(id, BlockKind::paragraph(content), style))
    }

    pub fn add_heading(&mut self, level: u8, content: InlineContent) -> BlockId {
        let id = self.alloc_block_id();
        let style = BlockStyle::named(StyleId::heading(level));
        self.push_block(BlockNode::new(
            id,
            BlockKind::heading(level.clamp(1, 6), false, content),
            style,
        ))
    }

    pub fn add_list_item(
        &mut self,
        list_id: ListId,
        kind: ListKind,
        indent_level: u8,
        checked: Option<bool>,
        content: InlineContent,
    ) -> BlockId {
        let id = self.alloc_block_id();
        let indent = 24.0 * (indent_level as f32 + 1.0);
        let mut style = BlockStyle::default().with_indent(indent, 0.0);
        style.space_after_pt = Some(4.0);
        self.push_block(BlockNode::new(
            id,
            BlockKind::list_item(list_id, kind, indent_level, checked, content),
            style,
        ))
    }

    pub fn add_code_block(&mut self, language: Option<String>, content: InlineContent) -> BlockId {
        let id = self.alloc_block_id();
        let style = BlockStyle::named(StyleId::CODE_BLOCK);
        self.push_block(BlockNode::new(
            id,
            BlockKind::code_block(language, content),
            style,
        ))
    }

    pub fn add_blockquote(&mut self, children: Vec<BlockNode>) -> BlockId {
        let id = self.alloc_block_id();
        let style = BlockStyle {
            indent_start_pt: 16.0,
            space_before_pt: Some(6.0),
            space_after_pt: Some(10.0),
            ..BlockStyle::default()
        };
        self.push_block(BlockNode::new(id, BlockKind::blockquote(children), style))
    }

    pub fn add_horizontal_rule(&mut self) -> BlockId {
        let id = self.alloc_block_id();
        let style = BlockStyle {
            space_before_pt: Some(10.0),
            space_after_pt: Some(10.0),
            ..BlockStyle::default()
        };
        self.push_block(BlockNode::new(id, BlockKind::horizontal_rule(), style))
    }

    /// Appends a typed custom leaf block node bound to [`BlockSpec`] `S`.
    pub fn add_leaf_block<S: BlockSpec<Shape = block_shape::Leaf>>(
        &mut self,
        data: S::Data,
    ) -> BlockId {
        let id = self.alloc_block_id();
        let style = BlockStyle {
            space_before_pt: Some(6.0),
            space_after_pt: Some(8.0),
            ..BlockStyle::default()
        };
        self.push_block(BlockNode::new(id, BlockKind::leaf::<S>(data), style))
    }

    /// Appends a typed custom text block node bound to [`BlockSpec`] `S`.
    pub fn add_text_block<S: BlockSpec<Shape = block_shape::Text>>(
        &mut self,
        data: S::Data,
        content: InlineContent,
        style: BlockStyle,
    ) -> BlockId {
        let id = self.alloc_block_id();
        self.push_block(BlockNode::new(
            id,
            BlockKind::text::<S>(data, content),
            style,
        ))
    }

    /// Appends a typed custom container block node bound to [`BlockSpec`] `S`.
    pub fn add_container_block<S: BlockSpec<Shape = block_shape::Container>>(
        &mut self,
        data: S::Data,
        children: Vec<BlockNode>,
    ) -> BlockId {
        let id = self.alloc_block_id();
        let style = BlockStyle {
            space_before_pt: Some(6.0),
            space_after_pt: Some(8.0),
            ..BlockStyle::default()
        };
        self.push_block(BlockNode::new(
            id,
            BlockKind::container::<S>(data, children),
            style,
        ))
    }

    /// Appends a typed custom grid block node bound to [`BlockSpec`] `S`.
    pub fn add_grid_block<S: BlockSpec<Shape = block_shape::Grid>>(
        &mut self,
        data: S::Data,
        table: TableBlock,
    ) -> BlockId {
        let id = self.alloc_block_id();
        self.push_block(BlockNode::new(
            id,
            BlockKind::grid::<S>(data, table),
            BlockStyle::default(),
        ))
    }

    /// Allocates a [`ListId`] greater than any list currently in this document.
    pub fn alloc_list_id(&self) -> ListId {
        let max_id = max_list_id_in_slice(&self.blocks);
        ListId(max_id.saturating_add(1))
    }

    pub fn top_level_index(&self, id: BlockId) -> Option<usize> {
        self.blocks.iter().position(|b| b.id == id)
    }

    pub fn find_block(&self, id: BlockId) -> Option<&BlockNode> {
        find_in_slice(&self.blocks, id)
    }

    pub fn find_block_mut(&mut self, id: BlockId) -> Option<&mut BlockNode> {
        find_in_slice_mut(&mut self.blocks, id)
    }

    /// Collects all text-bearing leaf blocks (including container and table cell children) in reading order.
    pub fn collect_leaf_blocks(&self) -> Vec<&BlockNode> {
        let mut leaves = Vec::new();
        collect_leaves_in_slice(&self.blocks, &mut leaves);
        leaves
    }

    /// Collects text-bearing leaf blocks currently visible under collapsible heading rules.
    pub fn collect_visible_leaf_blocks(&self) -> Vec<&BlockNode> {
        self.collect_visible_leaf_blocks_with(|_, collapsed| collapsed)
    }

    pub(crate) fn collect_visible_leaf_blocks_with(
        &self,
        collapsed: impl Fn(&BlockNode, bool) -> bool,
    ) -> Vec<&BlockNode> {
        let mut leaves = Vec::new();
        for (block, visible) in self
            .blocks
            .iter()
            .zip(self.top_level_visibility_with(collapsed))
        {
            if visible {
                collect_leaves_in_slice(std::slice::from_ref(block), &mut leaves);
            }
        }
        leaves
    }

    /// Reports visibility in top-level block order; footnote bodies are outside heading sections.
    pub fn top_level_visibility(&self) -> impl Iterator<Item = bool> + '_ {
        self.top_level_visibility_with(|_, collapsed| collapsed)
    }

    pub(crate) fn top_level_visibility_with<'document>(
        &'document self,
        collapsed: impl Fn(&BlockNode, bool) -> bool + 'document,
    ) -> impl Iterator<Item = bool> + 'document {
        let mut collapsed_level = None;
        let footnotes = self.content_end_index();
        self.blocks.iter().enumerate().map(move |(index, block)| {
            if index >= footnotes {
                return true;
            }
            let Some(heading) = block.kind.heading_data() else {
                return collapsed_level.is_none();
            };
            if collapsed_level.is_some_and(|level| heading.level > level) {
                return false;
            }
            collapsed_level = collapsed(block, heading.collapsed).then_some(heading.level);
            true
        })
    }

    /// Finds the enclosing [`ContainerTarget`] and child index of `block_id`.
    pub fn locate_block(&self, block_id: BlockId) -> Option<(ContainerTarget, usize)> {
        locate_in_slice(&self.blocks, ContainerTarget::Root, block_id)
    }

    /// Resolves the full [`PathSegment`] chain leading to `block_id`.
    pub fn path_for_block(&self, block_id: BlockId) -> Option<SmallVec<[PathSegment; 4]>> {
        let mut path = SmallVec::new();
        if build_path_in_slice(&self.blocks, block_id, &mut path) {
            Some(path)
        } else {
            None
        }
    }

    /// Constructs a [`DocPos`] targeting `block_id` at UTF-8 byte `offset`, preserving nested container paths.
    pub fn doc_pos_for_block(&self, block_id: BlockId, offset: usize) -> Option<DocPos> {
        let path = self.path_for_block(block_id)?;
        Some(DocPos { path, offset })
    }

    /// Returns an immutable slice of the blocks inside `target`.
    pub fn container_blocks(&self, target: ContainerTarget) -> Option<&[BlockNode]> {
        match target {
            ContainerTarget::Root => Some(&self.blocks),
            ContainerTarget::Container(container_id) => {
                let block = self.find_block(container_id)?;
                block.kind.children()
            }
            ContainerTarget::TableCell { table_id, row, col } => {
                let block = self.find_block(table_id)?;
                let table = block.kind.table_block()?;
                table
                    .rows
                    .get(row)
                    .and_then(|table_row| table_row.cells.get(col))
                    .map(|cell| cell.blocks.as_slice())
            }
        }
    }

    pub(crate) fn is_slotted_target(&self, target: ContainerTarget) -> bool {
        match target {
            ContainerTarget::Container(id) => self
                .find_block(id)
                .is_some_and(|block| block.kind.editable_slots().is_some()),
            _ => false,
        }
    }

    pub(crate) fn is_editable_slot(&self, id: BlockId) -> bool {
        self.locate_block(id)
            .is_some_and(|(parent, _)| self.is_slotted_target(parent))
    }

    /// Returns a mutable reference to the block list inside `target`.
    pub fn container_blocks_mut(&mut self, target: ContainerTarget) -> Option<&mut Vec<BlockNode>> {
        match target {
            ContainerTarget::Root => Some(&mut self.blocks),
            ContainerTarget::Container(container_id) => {
                let block = self.find_block_mut(container_id)?;
                block.kind.children_mut()
            }
            ContainerTarget::TableCell { table_id, row, col } => {
                let block = self.find_block_mut(table_id)?;
                let table = block.kind.table_block_mut()?;
                table
                    .rows
                    .get_mut(row)
                    .and_then(|table_row| table_row.cells.get_mut(col))
                    .map(|cell| &mut cell.blocks)
            }
        }
    }

    pub fn toggle_heading_collapsed(&mut self, id: BlockId) -> Option<bool> {
        let block = self.find_block_mut(id)?;
        let mut heading = block.kind.heading_data()?;
        heading.collapsed = !heading.collapsed;
        let state = heading.collapsed;
        *block.kind.data_mut() = CustomPayload::typed(heading);
        block.bump_version();
        Some(state)
    }

    /// Toggles the checked state of a checklist list item, returning the new state.
    pub fn toggle_checklist_item(&mut self, id: BlockId) -> Option<bool> {
        let block = self.find_block_mut(id)?;
        let mut item = block.kind.list_item_data()?;
        let is_checked = item.checked.as_mut()?;
        *is_checked = !*is_checked;
        let state = *is_checked;
        *block.kind.data_mut() = CustomPayload::typed(item);
        block.bump_version();
        Some(state)
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}

fn collect_leaves_in_slice<'doc>(blocks: &'doc [BlockNode], out: &mut Vec<&'doc BlockNode>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Container { children, .. } => collect_leaves_in_slice(children, out),
            BlockKind::Grid { table, .. } => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_leaves_in_slice(&cell.blocks, out);
                    }
                }
            }
            BlockKind::Text { .. } => out.push(block),
            BlockKind::Leaf { .. } => {}
        }
    }
}

fn max_list_id_in_slice(blocks: &[BlockNode]) -> u64 {
    let mut max_id = 0u64;
    for block in blocks {
        if let Some(item) = block.kind.list_item_data() {
            max_id = max_id.max(item.list_id.0);
        }
        match &block.kind {
            BlockKind::Container { children, .. } => {
                max_id = max_id.max(max_list_id_in_slice(children));
            }
            BlockKind::Grid { table, .. } => {
                for row in &table.rows {
                    for cell in &row.cells {
                        max_id = max_id.max(max_list_id_in_slice(&cell.blocks));
                    }
                }
            }
            BlockKind::Text { .. } | BlockKind::Leaf { .. } => {}
        }
    }
    max_id
}

fn locate_in_slice(
    blocks: &[BlockNode],
    current_target: ContainerTarget,
    block_id: BlockId,
) -> Option<(ContainerTarget, usize)> {
    for (index, block) in blocks.iter().enumerate() {
        if block.id == block_id {
            return Some((current_target, index));
        }
        match &block.kind {
            BlockKind::Container { children, .. } => {
                if let Some(found) =
                    locate_in_slice(children, ContainerTarget::Container(block.id), block_id)
                {
                    return Some(found);
                }
            }
            BlockKind::Grid { table, .. } => {
                for (row_index, row) in table.rows.iter().enumerate() {
                    for (col_index, cell) in row.cells.iter().enumerate() {
                        let cell_target = ContainerTarget::TableCell {
                            table_id: block.id,
                            row: row_index,
                            col: col_index,
                        };
                        if let Some(found) = locate_in_slice(&cell.blocks, cell_target, block_id) {
                            return Some(found);
                        }
                    }
                }
            }
            BlockKind::Text { .. } | BlockKind::Leaf { .. } => {}
        }
    }
    None
}

fn build_path_in_slice(
    blocks: &[BlockNode],
    block_id: BlockId,
    path: &mut SmallVec<[PathSegment; 4]>,
) -> bool {
    for block in blocks {
        if block.id == block_id {
            path.push(PathSegment::Block(block.id));
            return true;
        }
        match &block.kind {
            BlockKind::Container { children, .. } => {
                path.push(PathSegment::Block(block.id));
                if build_path_in_slice(children, block_id, path) {
                    return true;
                }
                path.pop();
            }
            BlockKind::Grid { table, .. } => {
                for (row_index, row) in table.rows.iter().enumerate() {
                    for (col_index, cell) in row.cells.iter().enumerate() {
                        path.push(PathSegment::TableCell {
                            table_id: block.id,
                            row: row_index,
                            col: col_index,
                        });
                        if build_path_in_slice(&cell.blocks, block_id, path) {
                            return true;
                        }
                        path.pop();
                    }
                }
            }
            BlockKind::Text { .. } | BlockKind::Leaf { .. } => {}
        }
    }
    false
}

fn find_in_slice(blocks: &[BlockNode], id: BlockId) -> Option<&BlockNode> {
    for block in blocks {
        if block.id == id {
            return Some(block);
        }
        match &block.kind {
            BlockKind::Container { children, .. } => {
                if let Some(found) = find_in_slice(children, id) {
                    return Some(found);
                }
            }
            BlockKind::Grid { table, .. } => {
                for row in &table.rows {
                    for cell in &row.cells {
                        if let Some(found) = find_in_slice(&cell.blocks, id) {
                            return Some(found);
                        }
                    }
                }
            }
            BlockKind::Text { .. } | BlockKind::Leaf { .. } => {}
        }
    }
    None
}

fn max_block_id_in_node(block: &BlockNode) -> u64 {
    let mut max_id = block.id.0;
    match &block.kind {
        BlockKind::Container { children, .. } => {
            for child in children {
                max_id = max_id.max(max_block_id_in_node(child));
            }
        }
        BlockKind::Grid { table, .. } => {
            for row in &table.rows {
                for cell in &row.cells {
                    max_id = max_id.max(cell.id.0);
                    for child in &cell.blocks {
                        max_id = max_id.max(max_block_id_in_node(child));
                    }
                }
            }
        }
        BlockKind::Text { .. } | BlockKind::Leaf { .. } => {}
    }
    max_id
}

fn find_in_slice_mut(blocks: &mut [BlockNode], id: BlockId) -> Option<&mut BlockNode> {
    for block in blocks {
        if block.id == id {
            return Some(block);
        }
        match &mut block.kind {
            BlockKind::Container { children, .. } => {
                if let Some(found) = find_in_slice_mut(children, id) {
                    return Some(found);
                }
            }
            BlockKind::Grid { table, .. } => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        if let Some(found) = find_in_slice_mut(&mut cell.blocks, id) {
                            return Some(found);
                        }
                    }
                }
            }
            BlockKind::Text { .. } | BlockKind::Leaf { .. } => {}
        }
    }
    None
}
