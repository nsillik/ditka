//! Occupancy-aware edits for rectangular table selections and explicitly targeted table regions.
use crate::model::block::{
    BlockId, BlockKind, BlockNode, CellVAlign, ColumnSpec, Document, TableBlock, TableCell,
    TableRow,
};
use crate::model::clipboard::{
    ClipboardBlock, ClipboardFragment, ClipboardTable, ClipboardTableCell, ClipboardTableRow,
};
use crate::model::inline::InlineContent;
use crate::model::selection::{Affinity, DocumentSelection, PathSegment};
use crate::model::style::{BlockStyle, RgbaColor, TextAlign};
use crate::model::transaction::{Step, Transaction};
use serde::{Deserialize, Serialize};
use std::ops::{Range, RangeInclusive};

/// Identifies which table (and optional row, column, or cell range) a [`GridCommand`] targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TableTarget {
    /// Resolve the target from the active [`DocumentSelection`].
    #[default]
    Selection,
    /// Target an entire table block.
    Table { table_id: BlockId },
    /// Target a half-open row range `start..end` on `table_id`.
    Rows {
        table_id: BlockId,
        start: usize,
        end: usize,
    },
    /// Target a half-open visual column range `start..end` on `table_id`.
    Columns {
        table_id: BlockId,
        start: usize,
        end: usize,
    },
    /// Target a rectangular visual cell region `(anchor_row, anchor_col)..=(focus_row, focus_col)`.
    Cells {
        table_id: BlockId,
        anchor: (usize, usize),
        focus: (usize, usize),
    },
}

impl TableTarget {
    /// Targets the entire table identified by `table_id`.
    pub const fn table(table_id: BlockId) -> Self {
        Self::Table { table_id }
    }

    /// Targets a single row `row` on `table_id`.
    pub const fn row(table_id: BlockId, row: usize) -> Self {
        Self::Rows {
            table_id,
            start: row,
            end: row.saturating_add(1),
        }
    }

    /// Targets the half-open row range `start..end` on `table_id`.
    pub const fn rows(table_id: BlockId, start: usize, end: usize) -> Self {
        Self::Rows {
            table_id,
            start,
            end,
        }
    }

    /// Targets a single visual column `col` on `table_id`.
    pub const fn column(table_id: BlockId, col: usize) -> Self {
        Self::Columns {
            table_id,
            start: col,
            end: col.saturating_add(1),
        }
    }

    /// Targets the half-open visual column range `start..end` on `table_id`.
    pub const fn columns(table_id: BlockId, start: usize, end: usize) -> Self {
        Self::Columns {
            table_id,
            start,
            end,
        }
    }

    /// Targets a single visual cell `(row, col)` on `table_id`.
    pub const fn cell(table_id: BlockId, row: usize, col: usize) -> Self {
        Self::Cells {
            table_id,
            anchor: (row, col),
            focus: (row, col),
        }
    }

    /// Targets the inclusive visual cell rectangle between `anchor` and `focus` on `table_id`.
    pub const fn cells(table_id: BlockId, anchor: (usize, usize), focus: (usize, usize)) -> Self {
        Self::Cells {
            table_id,
            anchor,
            focus,
        }
    }

    /// Returns the explicit table block ID, or `None` for [`Self::Selection`].
    pub const fn table_id(&self) -> Option<BlockId> {
        match *self {
            Self::Selection => None,
            Self::Table { table_id }
            | Self::Rows { table_id, .. }
            | Self::Columns { table_id, .. }
            | Self::Cells { table_id, .. } => Some(table_id),
        }
    }
}

/// Occupancy-aware table grid editing commands dispatched via [`crate::model::command::RichCommand::Grid`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GridCommand {
    ClearSelection,
    ClearCells {
        #[serde(default)]
        target: TableTarget,
    },
    PasteHtml {
        html: String,
    },
    PasteTsv {
        text: String,
    },
    InsertRow {
        #[serde(default)]
        target: TableTarget,
        after: bool,
    },
    DeleteRows {
        #[serde(default)]
        target: TableTarget,
    },
    InsertColumn {
        #[serde(default)]
        target: TableTarget,
        after: bool,
    },
    DeleteColumns {
        #[serde(default)]
        target: TableTarget,
    },
    DuplicateRows {
        #[serde(default)]
        target: TableTarget,
    },
    DuplicateColumns {
        #[serde(default)]
        target: TableTarget,
    },
    ToggleHeaderRow {
        #[serde(default)]
        target: TableTarget,
    },
    SetCellBackground {
        #[serde(default)]
        target: TableTarget,
        background: Option<RgbaColor>,
    },
    SetCellVAlign {
        #[serde(default)]
        target: TableTarget,
        valign: CellVAlign,
    },
    MoveRows {
        #[serde(default)]
        table_id: Option<BlockId>,
        start: usize,
        end: usize,
        to: usize,
    },
    MoveColumns {
        #[serde(default)]
        table_id: Option<BlockId>,
        start: usize,
        end: usize,
        to: usize,
    },
    SortRows {
        #[serde(default)]
        table_id: Option<BlockId>,
        start: usize,
        end: usize,
        column: usize,
        descending: bool,
    },
    Subdivide {
        #[serde(default)]
        target: TableTarget,
        rows: usize,
        columns: usize,
    },
    SetColumnKind {
        #[serde(default)]
        table_id: Option<BlockId>,
        column: usize,
        kind: Option<crate::model::components::PlaceholderKind>,
    },
    SelectRows {
        #[serde(default)]
        table_id: Option<BlockId>,
        start: usize,
        end: usize,
    },
    SelectColumns {
        #[serde(default)]
        table_id: Option<BlockId>,
        start: usize,
        end: usize,
    },
}

impl GridCommand {
    pub fn command_id(&self) -> &'static str {
        match self {
            Self::ClearSelection => "rich.grid.clear",
            Self::ClearCells { .. } => "rich.grid.clear_cells",
            Self::PasteHtml { .. } => "rich.grid.paste_html",
            Self::PasteTsv { .. } => "rich.grid.paste_tsv",
            Self::InsertRow { .. } => "rich.grid.insert_row",
            Self::DeleteRows { .. } => "rich.grid.delete_rows",
            Self::InsertColumn { .. } => "rich.grid.insert_column",
            Self::DeleteColumns { .. } => "rich.grid.delete_columns",
            Self::DuplicateRows { .. } => "rich.grid.duplicate_rows",
            Self::DuplicateColumns { .. } => "rich.grid.duplicate_columns",
            Self::ToggleHeaderRow { .. } => "rich.grid.toggle_header_row",
            Self::SetCellBackground { .. } => "rich.grid.set_cell_background",
            Self::SetCellVAlign { .. } => "rich.grid.set_cell_valign",
            Self::MoveRows { .. } => "rich.grid.move_rows",
            Self::MoveColumns { .. } => "rich.grid.move_columns",
            Self::SortRows { .. } => "rich.grid.sort_rows",
            Self::Subdivide { .. } => "rich.grid.subdivide",
            Self::SetColumnKind { .. } => "rich.grid.set_column_kind",
            Self::SelectRows { .. } => "rich.grid.select_rows",
            Self::SelectColumns { .. } => "rich.grid.select_columns",
        }
    }

    pub fn is_document_mutation(&self) -> bool {
        !matches!(self, Self::SelectRows { .. } | Self::SelectColumns { .. })
    }
}

fn table_position(selection: &DocumentSelection) -> Option<(BlockId, (usize, usize), bool)> {
    match selection {
        DocumentSelection::TableCells {
            table_id,
            anchor_cell,
            focus_cell,
        } => Some((
            *table_id,
            (
                anchor_cell.0.min(focus_cell.0),
                anchor_cell.1.min(focus_cell.1),
            ),
            true,
        )),
        DocumentSelection::Text { focus, .. } => focus.path.iter().rev().find_map(|segment| {
            if let PathSegment::TableCell { table_id, row, col } = *segment {
                Some((table_id, (row, col), false))
            } else {
                None
            }
        }),
    }
}

fn resolve_table_id(
    explicit: Option<BlockId>,
    selection: Option<&DocumentSelection>,
) -> Option<BlockId> {
    explicit.or_else(|| selection.and_then(table_position).map(|(id, _, _)| id))
}

fn resolve_target_table_id(
    target: TableTarget,
    selection: Option<&DocumentSelection>,
) -> Option<BlockId> {
    resolve_table_id(target.table_id(), selection)
}

fn resolve_row_range(
    table: &TableBlock,
    table_id: BlockId,
    target: TableTarget,
    selection: Option<&DocumentSelection>,
) -> Option<Range<usize>> {
    let row_count = table.rows.len();
    if row_count == 0 {
        return None;
    }
    let range = match target {
        TableTarget::Selection => match selection? {
            DocumentSelection::TableCells {
                table_id: selected_table_id,
                anchor_cell,
                focus_cell,
            } if *selected_table_id == table_id => {
                anchor_cell.0.min(focus_cell.0)..(anchor_cell.0.max(focus_cell.0) + 1)
            }
            DocumentSelection::Text { .. } => {
                let (selected_table_id, (row, _), _) = table_position(selection?)?;
                if selected_table_id != table_id {
                    return None;
                }
                row..(row + 1)
            }
            _ => return None,
        },
        TableTarget::Table { .. } => 0..row_count,
        TableTarget::Rows { start, end, .. } => start..end,
        TableTarget::Cells { anchor, focus, .. } => {
            anchor.0.min(focus.0)..(anchor.0.max(focus.0) + 1)
        }
        TableTarget::Columns { .. } => return None,
    };
    (!range.is_empty() && range.end <= row_count).then_some(range)
}

fn resolve_column_range(
    table: &TableBlock,
    table_id: BlockId,
    target: TableTarget,
    selection: Option<&DocumentSelection>,
) -> Option<Range<usize>> {
    let col_count = table.grid_col_count();
    if col_count == 0 {
        return None;
    }
    let range = match target {
        TableTarget::Selection => match selection? {
            DocumentSelection::TableCells {
                table_id: selected_table_id,
                anchor_cell,
                focus_cell,
            } if *selected_table_id == table_id => {
                anchor_cell.1.min(focus_cell.1)..(anchor_cell.1.max(focus_cell.1) + 1)
            }
            DocumentSelection::Text { .. } => {
                let (selected_table_id, (row, cell_index), _) = table_position(selection?)?;
                if selected_table_id != table_id {
                    return None;
                }
                let placement = table.placement_for_stored_cell(row, cell_index)?;
                placement.visual_col..(placement.visual_col + 1)
            }
            _ => return None,
        },
        TableTarget::Table { .. } => 0..col_count,
        TableTarget::Columns { start, end, .. } => start..end,
        TableTarget::Cells { anchor, focus, .. } => {
            anchor.1.min(focus.1)..(anchor.1.max(focus.1) + 1)
        }
        TableTarget::Rows { .. } => return None,
    };
    (!range.is_empty() && range.end <= col_count).then_some(range)
}

fn resolve_cell_rect(
    table: &TableBlock,
    table_id: BlockId,
    target: TableTarget,
    selection: Option<&DocumentSelection>,
) -> Option<(RangeInclusive<usize>, RangeInclusive<usize>)> {
    let row_count = table.rows.len();
    let col_count = table.grid_col_count();
    if row_count == 0 || col_count == 0 {
        return None;
    }
    let (rows, cols) = match target {
        TableTarget::Selection => match selection? {
            DocumentSelection::TableCells {
                table_id: selected_table_id,
                anchor_cell,
                focus_cell,
            } if *selected_table_id == table_id => (
                anchor_cell.0.min(focus_cell.0)..=anchor_cell.0.max(focus_cell.0),
                anchor_cell.1.min(focus_cell.1)..=anchor_cell.1.max(focus_cell.1),
            ),
            DocumentSelection::Text { .. } => {
                let (selected_table_id, (row, cell_index), _) = table_position(selection?)?;
                if selected_table_id != table_id {
                    return None;
                }
                let placement = table.placement_for_stored_cell(row, cell_index)?;
                (
                    placement.row_index..=placement.row_index,
                    placement.visual_col..=placement.visual_col,
                )
            }
            _ => return None,
        },
        TableTarget::Table { .. } => (0..=(row_count - 1), 0..=(col_count - 1)),
        TableTarget::Rows { start, end, .. } => {
            if start >= end || end > row_count {
                return None;
            }
            (start..=(end - 1), 0..=(col_count - 1))
        }
        TableTarget::Columns { start, end, .. } => {
            if start >= end || end > col_count {
                return None;
            }
            (0..=(row_count - 1), start..=(end - 1))
        }
        TableTarget::Cells { anchor, focus, .. } => (
            anchor.0.min(focus.0)..=anchor.0.max(focus.0),
            anchor.1.min(focus.1)..=anchor.1.max(focus.1),
        ),
    };
    (*rows.end() < row_count && *cols.end() < col_count).then_some((rows, cols))
}

fn resolve_single_visual_cell(
    table: &TableBlock,
    table_id: BlockId,
    target: TableTarget,
    selection: Option<&DocumentSelection>,
) -> Option<(usize, usize)> {
    match target {
        TableTarget::Selection => match selection? {
            DocumentSelection::TableCells {
                table_id: selected_table_id,
                anchor_cell,
                focus_cell,
            } if *selected_table_id == table_id && anchor_cell == focus_cell => Some(*anchor_cell),
            DocumentSelection::Text { .. } => {
                let (selected_table_id, (row, cell_index), _) = table_position(selection?)?;
                if selected_table_id != table_id {
                    return None;
                }
                let placement = table.placement_for_stored_cell(row, cell_index)?;
                Some((placement.row_index, placement.visual_col))
            }
            _ => None,
        },
        TableTarget::Cells { anchor, focus, .. } if anchor == focus => Some(anchor),
        _ => None,
    }
}

impl Document {
    /// Builds a [`DocumentSelection::TableCells`] covering the half-open row range `start..end`.
    pub fn select_table_rows(
        &self,
        table_id: BlockId,
        start: usize,
        end: usize,
    ) -> Option<DocumentSelection> {
        let table = self.find_block(table_id)?.kind.table_block()?;
        let row_count = table.rows.len();
        let col_count = table.grid_col_count();
        if start >= end || end > row_count || col_count == 0 {
            return None;
        }
        Some(DocumentSelection::TableCells {
            table_id,
            anchor_cell: (start, 0),
            focus_cell: (end - 1, col_count - 1),
        })
    }

    /// Builds a [`DocumentSelection::TableCells`] covering the half-open visual column range `start..end`.
    pub fn select_table_columns(
        &self,
        table_id: BlockId,
        start: usize,
        end: usize,
    ) -> Option<DocumentSelection> {
        let table = self.find_block(table_id)?.kind.table_block()?;
        let row_count = table.rows.len();
        let col_count = table.grid_col_count();
        if start >= end || end > col_count || row_count == 0 {
            return None;
        }
        Some(DocumentSelection::TableCells {
            table_id,
            anchor_cell: (0, start),
            focus_cell: (row_count - 1, end - 1),
        })
    }

    /// Resolves a non-mutating [`GridCommand`] selection update (`SelectRows` or `SelectColumns`).
    pub fn build_grid_selection(
        &self,
        command: &GridCommand,
        selection: Option<&DocumentSelection>,
    ) -> Option<DocumentSelection> {
        match command {
            GridCommand::SelectRows {
                table_id,
                start,
                end,
            } => {
                let resolved_table_id = resolve_table_id(*table_id, selection)?;
                self.select_table_rows(resolved_table_id, *start, *end)
            }
            GridCommand::SelectColumns {
                table_id,
                start,
                end,
            } => {
                let resolved_table_id = resolve_table_id(*table_id, selection)?;
                self.select_table_columns(resolved_table_id, *start, *end)
            }
            _ => None,
        }
    }

    pub fn build_grid_transaction(
        &mut self,
        command: &GridCommand,
        selection: Option<&DocumentSelection>,
    ) -> Option<Transaction> {
        match command {
            GridCommand::SelectRows { .. } | GridCommand::SelectColumns { .. } => return None,
            GridCommand::InsertRow { target, after } => {
                let table_id = resolve_target_table_id(*target, selection)?;
                let table = self.find_block(table_id)?.kind.table_block()?;
                let range = resolve_row_range(table, table_id, *target, selection)?;
                let target_row = if *after { range.end - 1 } else { range.start };
                let selection_in_table = selection
                    .and_then(table_position)
                    .is_some_and(|(id, _, _)| id == table_id);
                let mut transaction = self.build_insert_table_row_transaction(
                    table_id,
                    target_row,
                    *after,
                    selection.cloned(),
                )?;
                if !selection_in_table {
                    transaction.selection_after = selection.cloned();
                }
                return Some(transaction);
            }
            GridCommand::DeleteRows { target } => {
                let table_id = resolve_target_table_id(*target, selection)?;
                let table = self.find_block(table_id)?.kind.table_block()?;
                let range = resolve_row_range(table, table_id, *target, selection)?;
                let selection_in_table = selection
                    .and_then(table_position)
                    .is_some_and(|(id, _, _)| id == table_id);
                let mut transaction =
                    self.build_delete_table_row_transaction(table_id, range, selection.cloned())?;
                if !selection_in_table {
                    transaction.selection_after = selection.cloned();
                }
                return Some(transaction);
            }
            GridCommand::InsertColumn { target, after } => {
                let table_id = resolve_target_table_id(*target, selection)?;
                let table = self.find_block(table_id)?.kind.table_block()?;
                let range = resolve_column_range(table, table_id, *target, selection)?;
                let target_col = if *after { range.end - 1 } else { range.start };
                let selection_in_table = selection
                    .and_then(table_position)
                    .is_some_and(|(id, _, _)| id == table_id);
                let mut transaction = self.build_insert_table_column_transaction(
                    table_id,
                    target_col,
                    *after,
                    selection.cloned(),
                )?;
                if !selection_in_table {
                    transaction.selection_after = selection.cloned();
                }
                return Some(transaction);
            }
            GridCommand::DeleteColumns { target } => {
                let table_id = resolve_target_table_id(*target, selection)?;
                let table = self.find_block(table_id)?.kind.table_block()?;
                let range = resolve_column_range(table, table_id, *target, selection)?;
                let selection_in_table = selection
                    .and_then(table_position)
                    .is_some_and(|(id, _, _)| id == table_id);
                let mut transaction = self.build_delete_table_column_transaction(
                    table_id,
                    range,
                    selection.cloned(),
                )?;
                if !selection_in_table {
                    transaction.selection_after = selection.cloned();
                }
                return Some(transaction);
            }
            _ => {}
        }

        let target_table_id = match command {
            GridCommand::ClearSelection
            | GridCommand::PasteHtml { .. }
            | GridCommand::PasteTsv { .. } => resolve_table_id(None, selection)?,
            GridCommand::ClearCells { target }
            | GridCommand::DuplicateRows { target }
            | GridCommand::DuplicateColumns { target }
            | GridCommand::ToggleHeaderRow { target }
            | GridCommand::SetCellBackground { target, .. }
            | GridCommand::SetCellVAlign { target, .. }
            | GridCommand::Subdivide { target, .. } => resolve_target_table_id(*target, selection)?,
            GridCommand::MoveRows { table_id, .. }
            | GridCommand::MoveColumns { table_id, .. }
            | GridCommand::SortRows { table_id, .. }
            | GridCommand::SetColumnKind { table_id, .. } => {
                resolve_table_id(*table_id, selection)?
            }
            GridCommand::InsertRow { .. }
            | GridCommand::DeleteRows { .. }
            | GridCommand::InsertColumn { .. }
            | GridCommand::DeleteColumns { .. }
            | GridCommand::SelectRows { .. }
            | GridCommand::SelectColumns { .. } => return None,
        };

        self.build_grid_edit_transaction_for_table(
            target_table_id,
            selection,
            |document, table, into| match command {
                GridCommand::ClearSelection => {
                    let Some(selection) = selection else {
                        return false;
                    };
                    clear_cells(document, table, selection)
                }
                GridCommand::ClearCells { target } => {
                    let Some((rows, cols)) =
                        resolve_cell_rect(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    clear_cell_rect(document, table, rows, cols)
                }
                GridCommand::PasteTsv { text } => {
                    let Some(into) = into else {
                        return false;
                    };
                    paste_cells(document, table, into, &tsv_table(text))
                }
                GridCommand::PasteHtml { html } => {
                    let Some(into) = into else {
                        return false;
                    };
                    let fragment = ClipboardFragment::from_html(html);
                    if let [ClipboardBlock::Table(source)] = fragment.blocks.as_slice() {
                        paste_cells(document, table, into, source)
                    } else {
                        false
                    }
                }
                GridCommand::DuplicateRows { target } => {
                    let Some(range) = resolve_row_range(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    duplicate_rows(document, table, range)
                }
                GridCommand::DuplicateColumns { target } => {
                    let Some(range) =
                        resolve_column_range(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    duplicate_columns(document, table, range)
                }
                GridCommand::ToggleHeaderRow { target } => {
                    let Some(range) = resolve_row_range(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    toggle_header_rows(table, range)
                }
                GridCommand::SetCellBackground { target, background } => {
                    let Some((rows, cols)) =
                        resolve_cell_rect(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    set_cell_background(table, rows, cols, *background)
                }
                GridCommand::SetCellVAlign { target, valign } => {
                    let Some((rows, cols)) =
                        resolve_cell_rect(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    set_cell_valign(table, rows, cols, *valign)
                }
                GridCommand::MoveRows { start, end, to, .. } => move_rows(table, *start..*end, *to),
                GridCommand::MoveColumns { start, end, to, .. } => {
                    move_columns(table, *start..*end, *to)
                }
                GridCommand::SortRows {
                    start,
                    end,
                    column,
                    descending,
                    ..
                } => sort_rows(table, *start..*end, *column, *descending),
                GridCommand::SetColumnKind { column, kind, .. } => {
                    if *column >= table.grid_col_count()
                        || table.column_kinds.get(column).copied() == *kind
                    {
                        return false;
                    }
                    match kind {
                        Some(kind) => {
                            table.column_kinds.insert(*column, *kind);
                        }
                        None => {
                            table.column_kinds.remove(column);
                        }
                    }
                    true
                }
                GridCommand::Subdivide {
                    target,
                    rows,
                    columns,
                } => {
                    let Some(origin) =
                        resolve_single_visual_cell(table, target_table_id, *target, selection)
                    else {
                        return false;
                    };
                    subdivide(document, table, origin, *rows, *columns)
                }
                GridCommand::InsertRow { .. }
                | GridCommand::DeleteRows { .. }
                | GridCommand::InsertColumn { .. }
                | GridCommand::DeleteColumns { .. }
                | GridCommand::SelectRows { .. }
                | GridCommand::SelectColumns { .. } => false,
            },
        )
    }

    pub fn build_grid_paste_transaction(
        &mut self,
        source: &ClipboardTable,
        selection: &DocumentSelection,
    ) -> Option<Transaction> {
        let (table_id, _, _) = table_position(selection)?;
        self.build_grid_edit_transaction_for_table(
            table_id,
            Some(selection),
            |document, table, into| {
                let Some(into) = into else {
                    return false;
                };
                paste_cells(document, table, into, source)
            },
        )
    }

    fn build_grid_edit_transaction_for_table(
        &mut self,
        table_id: BlockId,
        selection: Option<&DocumentSelection>,
        edit: impl FnOnce(&mut Self, &mut TableBlock, Option<(usize, usize)>) -> bool,
    ) -> Option<Transaction> {
        let BlockKind::Grid {
            kind,
            data,
            mut table,
        } = self.find_block(table_id)?.kind.clone()
        else {
            return None;
        };
        let into = selection.and_then(|sel| {
            let (selected_table_id, pos, visual) = table_position(sel)?;
            if selected_table_id != table_id {
                return None;
            }
            if visual {
                Some(pos)
            } else {
                let placement = table.placement_for_stored_cell(pos.0, pos.1)?;
                Some((placement.row_index, placement.visual_col))
            }
        });
        let mut selection_after = selection.cloned();
        if !edit(self, &mut table, into) {
            return None;
        }
        let step = Step::SetBlockKind {
            block_id: table_id,
            kind: BlockKind::raw_grid(kind, data, table),
        };
        if let Some(DocumentSelection::Text {
            anchor,
            focus,
            affinity,
            goal_x,
            stored_marks,
        }) = selection
            && into.is_some()
            && let Step::SetBlockKind {
                kind: BlockKind::Grid { table, .. },
                ..
            } = &step
        {
            let remap = |position: &crate::model::selection::DocPos| {
                let mut path = position.path.clone();
                let leaf = position.leaf_block_id()?;
                for (row, line) in table.rows.iter().enumerate() {
                    for (col, cell) in line.cells.iter().enumerate() {
                        if let Some(length) = text_length(&cell.blocks, leaf) {
                            if let Some(segment) = path.iter_mut().find(|segment| matches!(
                                segment, PathSegment::TableCell { table_id: id, .. } if *id == table_id
                            )) {
                                *segment = PathSegment::TableCell { table_id, row, col };
                            }
                            return Some(crate::model::selection::DocPos {
                                path,
                                offset: position.offset.min(length),
                            });
                        }
                    }
                }
                None
            };
            if let (Some(anchor), Some(focus)) = (remap(anchor), remap(focus)) {
                selection_after = Some(DocumentSelection::Text {
                    anchor,
                    focus,
                    affinity: *affinity,
                    goal_x: *goal_x,
                    stored_marks: stored_marks.clone(),
                });
            } else if let Some(origin) = into
                && let (_, placements, occupancy) = table.resolve_grid()
                && let Some(placement) = occupancy
                    .get(origin.0)
                    .and_then(|slots| slots.get(origin.1))
                    .and_then(|slot| *slot)
                    .and_then(|index| placements.get(index))
                && let Some(first) = table
                    .rows
                    .get(placement.row_index)
                    .and_then(|row| row.cells.get(placement.cell_index))
                    .and_then(|cell| cell.blocks.first())
                && let Some(position) = self.table_cell_doc_pos(
                    table_id,
                    placement.row_index,
                    placement.cell_index,
                    first.id,
                    0,
                )
            {
                selection_after = Some(DocumentSelection::caret(position, Affinity::Downstream));
            }
        }
        Some(Transaction::new(vec![step]).with_selections(selection.cloned(), selection_after))
    }
}

fn text_length(blocks: &[BlockNode], id: BlockId) -> Option<usize> {
    blocks.iter().find_map(|block| {
        if block.id == id {
            return block.kind.inline_content().map(InlineContent::len);
        }
        match &block.kind {
            BlockKind::Container { children, .. } => text_length(children, id),
            BlockKind::Grid { table, .. } => table
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .find_map(|cell| text_length(&cell.blocks, id)),
            _ => None,
        }
    })
}

fn clear_cells(
    document: &mut Document,
    table: &mut TableBlock,
    selection: &DocumentSelection,
) -> bool {
    let DocumentSelection::TableCells {
        anchor_cell,
        focus_cell,
        ..
    } = selection
    else {
        return false;
    };
    let rows = anchor_cell.0.min(focus_cell.0)..=anchor_cell.0.max(focus_cell.0);
    let cols = anchor_cell.1.min(focus_cell.1)..=anchor_cell.1.max(focus_cell.1);
    clear_cell_rect(document, table, rows, cols)
}

fn clear_cell_rect(
    document: &mut Document,
    table: &mut TableBlock,
    rows: RangeInclusive<usize>,
    cols: RangeInclusive<usize>,
) -> bool {
    let (columns, placements, _) = table.resolve_grid();
    if *rows.end() >= table.rows.len() || *cols.end() >= columns {
        return false;
    }
    let mut changed = false;
    for placement in placements {
        if placement.row_index <= *rows.end()
            && placement.row_index + placement.rowspan > *rows.start()
            && placement.visual_col <= *cols.end()
            && placement.visual_col + placement.colspan > *cols.start()
            && let Some(cell) = table
                .rows
                .get_mut(placement.row_index)
                .and_then(|row| row.cells.get_mut(placement.cell_index))
        {
            if cell.blocks.len() == 1
                && cell.blocks[0].kind.is_paragraph()
                && cell.blocks[0]
                    .kind
                    .inline_content()
                    .is_some_and(InlineContent::is_empty)
            {
                continue;
            }
            replace_cell(document, cell, Vec::new());
            changed = true;
        }
    }
    changed
}

fn toggle_header_rows(table: &mut TableBlock, range: Range<usize>) -> bool {
    let Some(slice) = table.rows.get_mut(range) else {
        return false;
    };
    if slice.is_empty() {
        return false;
    }
    let next_value = !slice.iter().all(|row| row.is_header);
    for row in slice {
        row.is_header = next_value;
    }
    true
}

fn set_cell_background(
    table: &mut TableBlock,
    rows: RangeInclusive<usize>,
    cols: RangeInclusive<usize>,
    background: Option<RgbaColor>,
) -> bool {
    let (columns, placements, _) = table.resolve_grid();
    if *rows.end() >= table.rows.len() || *cols.end() >= columns {
        return false;
    }
    let mut changed = false;
    for placement in placements {
        if placement.row_index <= *rows.end()
            && placement.row_index + placement.rowspan > *rows.start()
            && placement.visual_col <= *cols.end()
            && placement.visual_col + placement.colspan > *cols.start()
            && let Some(cell) = table
                .rows
                .get_mut(placement.row_index)
                .and_then(|row| row.cells.get_mut(placement.cell_index))
            && cell.background != background
        {
            cell.background = background;
            changed = true;
        }
    }
    changed
}

fn set_cell_valign(
    table: &mut TableBlock,
    rows: RangeInclusive<usize>,
    cols: RangeInclusive<usize>,
    valign: CellVAlign,
) -> bool {
    let (columns, placements, _) = table.resolve_grid();
    if *rows.end() >= table.rows.len() || *cols.end() >= columns {
        return false;
    }
    let mut changed = false;
    for placement in placements {
        if placement.row_index <= *rows.end()
            && placement.row_index + placement.rowspan > *rows.start()
            && placement.visual_col <= *cols.end()
            && placement.visual_col + placement.colspan > *cols.start()
            && let Some(cell) = table
                .rows
                .get_mut(placement.row_index)
                .and_then(|row| row.cells.get_mut(placement.cell_index))
            && cell.valign != valign
        {
            cell.valign = valign;
            changed = true;
        }
    }
    changed
}

fn clone_block_with_fresh_ids(document: &mut Document, block: &BlockNode) -> BlockNode {
    let id = document.alloc_block_id();
    let kind = match &block.kind {
        BlockKind::Container {
            kind,
            data,
            children,
            editable_slots,
        } => {
            let cloned_children = children
                .iter()
                .map(|child| clone_block_with_fresh_ids(document, child))
                .collect();
            let mut next = BlockKind::raw_container(kind.clone(), data.clone(), cloned_children);
            if let (
                BlockKind::Container {
                    editable_slots: dst,
                    ..
                },
                Some(slots),
            ) = (&mut next, editable_slots.as_ref())
            {
                *dst = Some(slots.clone());
            }
            next
        }
        BlockKind::Grid { kind, data, table } => {
            let cloned_table = TableBlock {
                columns: table.columns.clone(),
                column_kinds: table.column_kinds.clone(),
                border_style: table.border_style,
                rows: table
                    .rows
                    .iter()
                    .map(|row| TableRow {
                        is_header: row.is_header,
                        cells: row
                            .cells
                            .iter()
                            .map(|cell| clone_cell_with_fresh_ids(document, cell))
                            .collect(),
                    })
                    .collect(),
            };
            BlockKind::raw_grid(kind.clone(), data.clone(), cloned_table)
        }
        other => other.clone(),
    };
    BlockNode {
        id,
        version: 1,
        kind,
        style: block.style.clone(),
        width_mode: block.width_mode,
    }
}

fn clone_cell_with_fresh_ids(document: &mut Document, cell: &TableCell) -> TableCell {
    TableCell {
        id: document.alloc_block_id(),
        colspan: cell.colspan,
        rowspan: cell.rowspan,
        background: cell.background,
        padding_pt: cell.padding_pt,
        valign: cell.valign,
        blocks: cell
            .blocks
            .iter()
            .map(|block| clone_block_with_fresh_ids(document, block))
            .collect(),
    }
}

fn duplicate_rows(document: &mut Document, table: &mut TableBlock, range: Range<usize>) -> bool {
    if range.is_empty() || range.end > table.rows.len() {
        return false;
    }
    let (_, placements, _) = table.resolve_grid();
    let crosses_boundary = placements.iter().any(|cell| {
        let cell_end = cell.row_index + cell.rowspan;
        (cell.row_index < range.start && cell_end > range.start)
            || (cell.row_index >= range.start && cell.row_index < range.end && cell_end > range.end)
    });
    if crosses_boundary {
        return false;
    }
    let Some(source_rows) = table.rows.get(range.clone()) else {
        return false;
    };
    let duplicated: Vec<TableRow> = source_rows
        .iter()
        .map(|row| TableRow {
            is_header: row.is_header,
            cells: row
                .cells
                .iter()
                .map(|cell| clone_cell_with_fresh_ids(document, cell))
                .collect(),
        })
        .collect();
    table.rows.splice(range.end..range.end, duplicated);
    true
}

fn duplicate_columns(document: &mut Document, table: &mut TableBlock, range: Range<usize>) -> bool {
    let (width, placements, _) = table.resolve_grid();
    if range.is_empty() || range.end > width {
        return false;
    }
    let crosses_boundary = placements.iter().any(|cell| {
        let cell_end = cell.visual_col + cell.colspan;
        (cell.visual_col < range.start && cell_end > range.start)
            || (cell.visual_col >= range.start
                && cell.visual_col < range.end
                && cell_end > range.end)
    });
    if crosses_boundary {
        return false;
    }
    for row_index in 0..table.rows.len() {
        let insert_at = placements
            .iter()
            .filter(|cell| cell.row_index == row_index && cell.visual_col < range.end)
            .count();
        let source_indices: Vec<usize> = placements
            .iter()
            .filter(|cell| cell.row_index == row_index && range.contains(&cell.visual_col))
            .map(|cell| cell.cell_index)
            .collect();
        let duplicated_cells: Vec<TableCell> = source_indices
            .into_iter()
            .filter_map(|cell_index| {
                table
                    .rows
                    .get(row_index)
                    .and_then(|row| row.cells.get(cell_index))
            })
            .cloned()
            .collect::<Vec<_>>()
            .iter()
            .map(|cell| clone_cell_with_fresh_ids(document, cell))
            .collect();
        if let Some(row) = table.rows.get_mut(row_index) {
            let clamped = insert_at.min(row.cells.len());
            row.cells.splice(clamped..clamped, duplicated_cells);
        }
    }
    let count = range.len();
    table.columns.resize(width, ColumnSpec::Auto);
    let duplicated_specs = table
        .columns
        .get(range.clone())
        .map(ToOwned::to_owned)
        .unwrap_or_default();
    table.columns.splice(range.end..range.end, duplicated_specs);
    let mut next_kinds = std::collections::BTreeMap::new();
    for (column, kind) in std::mem::take(&mut table.column_kinds) {
        if column < range.start {
            next_kinds.insert(column, kind);
        } else if range.contains(&column) {
            next_kinds.insert(column, kind);
            next_kinds.insert(column + count, kind);
        } else {
            next_kinds.insert(column + count, kind);
        }
    }
    table.column_kinds = next_kinds;
    true
}

fn replace_cell(document: &mut Document, cell: &mut TableCell, mut blocks: Vec<BlockNode>) {
    let old_first = cell.blocks.first();
    if blocks.is_empty() {
        blocks.push(BlockNode::new(
            old_first.map_or_else(|| document.alloc_block_id(), |block| block.id),
            BlockKind::paragraph(InlineContent::empty()),
            old_first.map_or_else(BlockStyle::default, |block| block.style.clone()),
        ));
    }
    if let Some(old) = old_first
        && let Some(first) = blocks.first_mut()
        && first.kind.inline_content().is_some()
    {
        first.id = old.id;
        first.version = old.version;
        first.bump_version();
    }
    cell.blocks = blocks;
}

fn tsv_table(text: &str) -> ClipboardTable {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    ClipboardTable {
        column_kinds: Default::default(),
        rows: normalized
            .strip_suffix('\n')
            .unwrap_or(&normalized)
            .split('\n')
            .map(|line| ClipboardTableRow {
                is_header: false,
                cells: line
                    .split('\t')
                    .map(|value| ClipboardTableCell {
                        rowspan: 1,
                        colspan: 1,
                        blocks: vec![ClipboardBlock::Paragraph {
                            content: InlineContent::plain(value),
                            align: TextAlign::Left,
                        }],
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn paste_cells(
    document: &mut Document,
    destination: &mut TableBlock,
    start: (usize, usize),
    source: &ClipboardTable,
) -> bool {
    let fragment = ClipboardFragment::from_blocks(vec![ClipboardBlock::Table(source.clone())]);
    let Some(BlockKind::Grid { table: source, .. }) = fragment
        .to_block_nodes(document)
        .pop()
        .map(|node| node.kind)
    else {
        return false;
    };
    let (width, source_cells, source_grid) = source.resolve_grid();
    let (destination_width, destination_cells, destination_grid) = destination.resolve_grid();
    if source_grid.is_empty()
        || source_grid.iter().flatten().any(Option::is_none)
        || start.0.saturating_add(source_grid.len()) > destination_grid.len()
        || start.1.saturating_add(width) > destination_width
    {
        return false;
    }
    let mut targets = Vec::with_capacity(source_cells.len());
    for cell in &source_cells {
        let row = start.0 + cell.row_index;
        let col = start.1 + cell.visual_col;
        let Some(target) =
            destination_grid[row][col].and_then(|index| destination_cells.get(index))
        else {
            return false;
        };
        if (
            target.row_index,
            target.visual_col,
            target.rowspan,
            target.colspan,
        ) != (row, col, cell.rowspan, cell.colspan)
        {
            return false;
        }
        targets.push((target.row_index, target.cell_index));
    }
    let mut source_rows = source.rows;
    for (cell, (row, col)) in source_cells.into_iter().zip(targets) {
        let blocks = std::mem::take(&mut source_rows[cell.row_index].cells[cell.cell_index].blocks);
        replace_cell(document, &mut destination.rows[row].cells[col], blocks);
    }
    true
}

fn permutation(length: usize, range: Range<usize>, to: usize) -> Option<Vec<usize>> {
    if range.is_empty()
        || range.end > length
        || to > length
        || (range.start..=range.end).contains(&to)
    {
        return None;
    }
    let mut order: Vec<_> = (0..length).collect();
    move_range(&mut order, range, to);
    let mut positions = vec![0; length];
    for (index, original) in order.into_iter().enumerate() {
        positions[original] = index;
    }
    Some(positions)
}

fn move_range<T>(items: &mut [T], range: Range<usize>, to: usize) {
    if to < range.start {
        items[to..range.end].rotate_right(range.len());
    } else {
        items[range.start..to].rotate_left(range.len());
    }
}

fn survives_move(positions: &[usize], start: usize, span: usize) -> bool {
    positions[start..start + span]
        .windows(2)
        .all(|pair| pair[0] + 1 == pair[1])
}

fn move_rows(table: &mut TableBlock, range: Range<usize>, to: usize) -> bool {
    let Some(positions) = permutation(table.rows.len(), range.clone(), to) else {
        return false;
    };
    if table
        .resolve_grid()
        .1
        .iter()
        .any(|cell| !survives_move(&positions, cell.row_index, cell.rowspan))
    {
        return false;
    }
    move_range(&mut table.rows, range, to);
    true
}

fn move_columns(table: &mut TableBlock, range: Range<usize>, to: usize) -> bool {
    let (width, cells, _) = table.resolve_grid();
    let Some(positions) = permutation(width, range.clone(), to) else {
        return false;
    };
    if cells
        .iter()
        .any(|cell| !survives_move(&positions, cell.visual_col, cell.colspan))
    {
        return false;
    }
    let mut by_row = vec![Vec::new(); table.rows.len()];
    for cell in cells {
        by_row[cell.row_index].push(positions[cell.visual_col]);
    }
    for (row, positions) in table.rows.iter_mut().zip(by_row) {
        let mut cells: Vec<_> = positions
            .into_iter()
            .zip(std::mem::take(&mut row.cells))
            .collect();
        cells.sort_unstable_by_key(|(position, _)| *position);
        row.cells = cells.into_iter().map(|(_, cell)| cell).collect();
    }
    table.columns.resize(width, ColumnSpec::Auto);
    move_range(&mut table.columns, range, to);
    table.column_kinds = std::mem::take(&mut table.column_kinds)
        .into_iter()
        .filter_map(|(column, kind)| Some((*positions.get(column)?, kind)))
        .collect();
    true
}

fn sort_rows(table: &mut TableBlock, range: Range<usize>, column: usize, descending: bool) -> bool {
    let (width, placements, grid) = table.resolve_grid();
    if range.is_empty()
        || range.end > table.rows.len()
        || column >= width
        || placements.iter().any(|cell| {
            cell.rowspan > 1
                && cell.row_index < range.end
                && cell.row_index + cell.rowspan > range.start
        })
    {
        return false;
    }
    let mut order: Vec<_> = range
        .filter(|&index| !table.rows[index].is_header)
        .map(|index| {
            let key = grid[index][column]
                .and_then(|slot| placements.get(slot))
                .map(|cell| {
                    table.rows[cell.row_index].cells[cell.cell_index]
                        .blocks
                        .iter()
                        .filter_map(|block| block.kind.inline_content())
                        .map(|inline| inline.text.as_str())
                        .collect::<String>()
                })
                .unwrap_or_default();
            (index, key)
        })
        .collect();
    let destination: Vec<_> = order.iter().map(|(index, _)| *index).collect();
    order.sort_by(|(_, left), (_, right)| {
        if descending {
            right.cmp(left)
        } else {
            left.cmp(right)
        }
    });
    if order
        .iter()
        .map(|(index, _)| *index)
        .eq(destination.iter().copied())
    {
        return false;
    }
    let moved: Vec<_> = order
        .into_iter()
        .map(|(index, _)| std::mem::take(&mut table.rows[index].cells))
        .collect();
    for (index, cells) in destination.into_iter().zip(moved) {
        table.rows[index].cells = cells;
    }
    true
}

fn subdivide(
    document: &mut Document,
    table: &mut TableBlock,
    origins: (usize, usize),
    rows: usize,
    columns: usize,
) -> bool {
    if rows == 0 || columns == 0 || rows > 64 || columns > 64 || (rows, columns) == (1, 1) {
        return false;
    }
    let (width, placements, grid) = table.resolve_grid();
    let Some(target) = grid
        .get(origins.0)
        .and_then(|line| line.get(origins.1))
        .and_then(|slot| *slot)
        .and_then(|index| placements.get(index))
        .copied()
    else {
        return false;
    };
    let row_break = target.row_index + target.rowspan;
    let column_break = target.visual_col + target.colspan;
    let extra_rows = rows.saturating_sub(target.rowspan);
    let extra_columns = columns.saturating_sub(target.colspan);
    let map_row = |index| index + if index >= row_break { extra_rows } else { 0 };
    let map_column = |index| {
        index
            + if index >= column_break {
                extra_columns
            } else {
                0
            }
    };
    let mut entries: Vec<Vec<(usize, TableCell)>> = (0..table.rows.len() + extra_rows)
        .map(|_| Vec::new())
        .collect();
    let mut headers = vec![false; entries.len()];
    for (index, row) in table.rows.iter().enumerate() {
        headers[map_row(index)..map_row(index + 1)].fill(row.is_header);
    }
    if placements.iter().any(|cell| {
        map_row(cell.row_index + cell.rowspan) - map_row(cell.row_index) > u16::MAX as usize
            || map_column(cell.visual_col + cell.colspan) - map_column(cell.visual_col)
                > u16::MAX as usize
    }) {
        return false;
    }
    let mut originals: Vec<_> = std::mem::take(&mut table.rows)
        .into_iter()
        .map(|row| row.cells.into_iter().map(Some).collect::<Vec<_>>())
        .collect();
    for placement in placements {
        let Some(mut cell) = originals[placement.row_index][placement.cell_index].take() else {
            continue;
        };
        let row = map_row(placement.row_index);
        let column = map_column(placement.visual_col);
        let row_span = map_row(placement.row_index + placement.rowspan) - row;
        let column_span = map_column(placement.visual_col + placement.colspan) - column;
        if placement != target {
            cell.rowspan = row_span as u16;
            cell.colspan = column_span as u16;
            entries[row].push((column, cell));
            continue;
        }
        let padding_pt = cell.padding_pt;
        let background = cell.background;
        let valign = cell.valign;
        cell.rowspan = (row_span / rows) as u16;
        cell.colspan = (column_span / columns) as u16;
        entries[row].push((column, cell));
        for r in 0..rows {
            for c in 0..columns {
                if r == 0 && c == 0 {
                    continue;
                }
                let block = BlockNode::new(
                    document.alloc_block_id(),
                    BlockKind::paragraph(InlineContent::empty()),
                    BlockStyle::default(),
                );
                entries[row + r * row_span / rows].push((
                    column + c * column_span / columns,
                    TableCell {
                        id: document.alloc_block_id(),
                        rowspan: (((r + 1) * row_span / rows) - (r * row_span / rows)) as u16,
                        colspan: (((c + 1) * column_span / columns) - (c * column_span / columns))
                            as u16,
                        padding_pt,
                        background,
                        valign,
                        blocks: vec![block],
                    },
                ));
            }
        }
    }
    table.rows = entries
        .into_iter()
        .zip(headers)
        .map(|(mut entries, is_header)| {
            entries.sort_unstable_by_key(|entry| entry.0);
            TableRow {
                is_header,
                cells: entries.into_iter().map(|(_, cell)| cell).collect(),
            }
        })
        .collect();
    if extra_columns > 0 {
        table.columns.resize(width, ColumnSpec::Auto);
        let fraction = (extra_columns + 1) as f32;
        let shared = match table.columns[column_break - 1] {
            ColumnSpec::FixedPt(width) => ColumnSpec::FixedPt(width / fraction),
            ColumnSpec::Ratio(weight) => ColumnSpec::Ratio(weight / fraction),
            ColumnSpec::Auto => ColumnSpec::Auto,
        };
        table.columns.splice(
            column_break - 1..column_break,
            std::iter::repeat_n(shared, extra_columns + 1),
        );
        let split_kind = table.column_kinds.get(&(column_break - 1)).copied();
        table.column_kinds = std::mem::take(&mut table.column_kinds)
            .into_iter()
            .map(|(column, kind)| {
                (
                    column
                        + if column >= column_break {
                            extra_columns
                        } else {
                            0
                        },
                    kind,
                )
            })
            .collect();
        if let Some(kind) = split_kind {
            table
                .column_kinds
                .extend((column_break..column_break + extra_columns).map(|column| (column, kind)));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdividing_cell_keeps_neighbors_and_restores_grid_on_undo() {
        let mut document = Document::new();
        document.blocks =
            ClipboardFragment::from_html("<table><tr><td>A</td><td>B</td></tr></table>")
                .to_block_nodes(&mut document);
        let id = document.blocks[0].id;
        let table = document.blocks[0].kind.table_block().unwrap();
        let right_id = table.rows[0].cells[1].id;
        let selection = DocumentSelection::TableCells {
            table_id: id,
            anchor_cell: (0, 0),
            focus_cell: (0, 0),
        };
        let transaction = document
            .build_grid_transaction(
                &GridCommand::Subdivide {
                    target: TableTarget::Selection,
                    rows: 2,
                    columns: 2,
                },
                Some(&selection),
            )
            .unwrap();
        let applied = document.apply(transaction);
        let table = document.blocks[0].kind.table_block().unwrap();
        assert_eq!(
            table
                .resolve_grid()
                .2
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            [3, 3]
        );
        assert_eq!(
            (table.rows[0].cells[2].id, table.rows[0].cells[2].rowspan),
            (right_id, 2)
        );
        document.apply(applied.inverse);
        let table = document.blocks[0].kind.table_block().unwrap();
        assert_eq!((table.rows.len(), table.rows[0].cells[1].id), (1, right_id));
    }
}
