//! Canvas pointer capture, reorder placement, and native file-drop forwarding.

use super::*;
use crate::layout::block::PlacedChildBlock;
use crate::layout::flow::VisibleBlock;
use crate::model::block::ContainerTarget;
use crate::model::edit::{GridCommand, StructureCommand};
use gpui_kit::{DispatchPhase, DragMoveEvent, ExternalPaths, HitboxId, MouseExitEvent};

/// A sibling block, table row, or visual table column to reorder within its current container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasDragSource {
    Block(BlockId),
    TableRow { table_id: BlockId, row: usize },
    TableColumn { table_id: BlockId, col: usize },
}

pub(super) struct CanvasDrag {
    source: CanvasDragSource,
    block_location: Option<(ContainerTarget, usize)>,
    revision: u64,
    position: GpuiPoint<Pixels>,
    drop: Option<(DragFrame, Option<ReorderDrop>)>,
}

#[derive(Clone, Copy, PartialEq)]
struct DragFrame {
    position: GpuiPoint<Pixels>,
    bounds: Bounds<Pixels>,
    viewport_state: (f32, f32, f32),
}

#[derive(Clone, Copy)]
struct ReorderDrop {
    to: usize,
    guide: Rect,
}

impl RichDocumentView {
    /// Starts a captured reorder from a primary mouse-down handler, for example on a host's
    /// Layer A grip. An existing text selection gesture or resize retains ownership of the pointer.
    /// Only a valid release on the canvas dispatches the existing undoable move command.
    pub fn start_canvas_drag(
        &mut self,
        source: CanvasDragSource,
        position: GpuiPoint<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.canvas_drag.is_some()
            || self.dragging
            || self.drag_origin.is_some()
            || self.image_resize_drag.is_some()
            || self.table_column_drag.is_some()
            || cx.has_active_drag()
            || !self.can_reorder(source)
            || self.viewport_bounds().is_none()
        {
            return false;
        }
        let block_location = match source {
            CanvasDragSource::Block(id) => {
                let Some(location) = self.document.locate_block(id) else {
                    return false;
                };
                Some(location)
            }
            CanvasDragSource::TableRow { table_id, row } => {
                if !self
                    .document
                    .find_block(table_id)
                    .and_then(|block| block.kind.table_block())
                    .is_some_and(|table| row < table.rows.len())
                {
                    return false;
                }
                None
            }
            CanvasDragSource::TableColumn { table_id, col } => {
                if !self
                    .document
                    .find_block(table_id)
                    .and_then(|block| block.kind.table_block())
                    .is_some_and(|table| col < table.grid_col_count())
                {
                    return false;
                }
                None
            }
        };
        window.focus(&self.focus_handle, cx);
        self.canvas_drag = Some(CanvasDrag {
            source,
            block_location,
            revision: self.document_revision,
            position,
            drop: None,
        });
        cx.stop_propagation();
        cx.notify();
        true
    }

    /// Cancels a captured reorder without modifying the document or history.
    pub fn cancel_canvas_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if self.canvas_drag.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    fn can_reorder(&self, source: CanvasDragSource) -> bool {
        self.source.is_none()
            && match source {
                CanvasDragSource::Block(_) => self.policy.editing.enabled,
                CanvasDragSource::TableRow { .. } | CanvasDragSource::TableColumn { .. } => {
                    self.policy.can_edit_table_structure()
                }
            }
    }

    pub(crate) fn canvas_drag_allowed(&self) -> bool {
        self.canvas_drag.as_ref().is_some_and(|drag| {
            drag.revision == self.document_revision && self.can_reorder(drag.source)
        })
    }

    pub(crate) fn register_canvas_pointer_handlers(
        view: &Entity<Self>,
        hitbox: HitboxId,
        window: &mut Window,
    ) {
        let entity = view.downgrade();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            if let Some(view) = entity.upgrade() {
                let position = hitbox.is_hovered(window).then_some(event.position);
                let current = view.read(cx);
                if current.canvas_drag.is_none()
                    && position.is_none()
                    && current.canvas_hover_position.is_none()
                {
                    return;
                }
                view.update(cx, |view, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some(drag) = &mut view.canvas_drag
                    {
                        drag.position = event.position;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    view.cancel_canvas_drag(cx);
                    view.update_canvas_hover(position, cx);
                });
            }
        });
        let entity = view.downgrade();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && let Some(view) = entity.upgrade()
                && view.read(cx).canvas_drag.is_some()
            {
                view.update(cx, |view, cx| {
                    view.finish_canvas_drag(event.position, window, cx);
                    view.update_canvas_hover(
                        hitbox.is_hovered(window).then_some(event.position),
                        cx,
                    );
                    cx.stop_propagation();
                });
            }
        });
        let entity = view.downgrade();
        window.on_mouse_event(move |_: &MouseExitEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture
                && let Some(view) = entity.upgrade()
            {
                view.update(cx, |view, cx| {
                    view.cancel_canvas_drag(cx);
                    view.update_canvas_hover(None, cx);
                    view.dismiss_overlays_where(|spec| spec.dismiss.hover_bridge, cx);
                    if view.external_drag_position.take().is_some() {
                        cx.notify();
                    }
                });
            }
        });
    }

    pub(crate) fn prepare_canvas_guides(
        &mut self,
        visible: &[VisibleBlock<GpuiGlyphBackend>],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Option<Rect>, Option<Rect>) {
        let mut reorder_guide = None;
        if self.canvas_drag_allowed()
            && let Some(drag) = &self.canvas_drag
        {
            let position = drag.position;
            let placement = self.reorder_drop(drag, position, visible);
            let frame = self.drag_frame(position);
            reorder_guide = placement.map(|drop| drop.guide);
            if let Some(drag) = &mut self.canvas_drag {
                drag.drop = Some((frame, placement));
            }
            self.schedule_canvas_drag_scroll(position, window, cx);
        } else {
            self.canvas_drag = None;
        }
        let file_caret = if cx.has_active_drag() {
            self.external_drag_position.and_then(|position| {
                let (pos, affinity) = self.file_drop_position(position, window)?;
                self.flow.caret_rect_in_visible(&pos, affinity, visible)
            })
        } else {
            self.external_drag_position = None;
            None
        };
        (reorder_guide, file_caret)
    }

    fn drag_frame(&self, position: GpuiPoint<Pixels>) -> DragFrame {
        DragFrame {
            position,
            bounds: self.last_viewport_bounds,
            viewport_state: self.canvas_viewport_state(),
        }
    }

    fn finish_canvas_drag(
        &mut self,
        position: GpuiPoint<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.canvas_drag_allowed() {
            self.cancel_canvas_drag(cx);
            return;
        }
        let Some(drag) = self.canvas_drag.take() else {
            return;
        };
        cx.notify();
        let frame = self.drag_frame(position);
        if !frame.bounds.contains(&position) {
            return;
        }
        let placement = match drag.drop {
            Some((previous, drop)) if previous == frame => drop,
            _ => {
                let mut shaper = GpuiShaper::with_extensions(window, &self.extensions)
                    .with_components(&self.document.components)
                    .with_optional_font_resolver(self.font_resolver.as_deref())
                    .with_ui_font_family(self.last_ui_font_family.clone());
                let visible = self.flow.layout_visible_blocks(
                    &self.document,
                    self.scroll_y,
                    frame.bounds.size.width.into(),
                    frame.bounds.size.height.into(),
                    0.0,
                    self.zoom,
                    &mut shaper,
                );
                self.reorder_drop(&drag, position, &visible)
            }
        };
        let Some(ReorderDrop { to, .. }) = placement else {
            return;
        };
        let command = match drag.source {
            CanvasDragSource::Block(block_id) => {
                RichCommand::Structure(StructureCommand::MoveSibling {
                    block_id,
                    to_index: to,
                })
            }
            CanvasDragSource::TableRow { table_id, row } => {
                RichCommand::Grid(GridCommand::MoveRows {
                    table_id: Some(table_id),
                    start: row,
                    end: row + 1,
                    to,
                })
            }
            CanvasDragSource::TableColumn { table_id, col } => {
                RichCommand::Grid(GridCommand::MoveColumns {
                    table_id: Some(table_id),
                    start: col,
                    end: col + 1,
                    to,
                })
            }
        };
        self.dispatch_command(command, cx);
    }

    fn reorder_drop(
        &self,
        drag: &CanvasDrag,
        position: GpuiPoint<Pixels>,
        visible: &[VisibleBlock<GpuiGlyphBackend>],
    ) -> Option<ReorderDrop> {
        if !self.last_viewport_bounds.contains(&position) {
            return None;
        }
        let pointer = self.window_point_to_canvas(position);
        match drag.source {
            CanvasDragSource::Block(_) => {
                let (parent, source_index) = drag.block_location?;
                let (index, bounds) = match parent {
                    ContainerTarget::Root => nearest_block(
                        visible.iter().map(|block| {
                            (
                                block.block_index,
                                Rect::new(
                                    block.x,
                                    block.y,
                                    block.layout.width,
                                    block.layout.height,
                                ),
                            )
                        }),
                        pointer.y,
                    ),
                    ContainerTarget::Container(id) => {
                        let (layout, origin) = self.flow.block_layout_in_visible(id, visible)?;
                        Rect::new(origin.x, origin.y, layout.width, layout.height)
                            .contains(pointer)
                            .then_some(())?;
                        nearest_child(layout.children()?, origin, pointer.y)
                    }
                    ContainerTarget::TableCell { table_id, row, col } => {
                        let (table, origin) = self.flow.table_rect_in_visible(table_id, visible)?;
                        let cell = table
                            .cells
                            .iter()
                            .find(|cell| cell.row == row && cell.cell_index == col)?;
                        let local = Point::new(pointer.x - origin.x, pointer.y - origin.y);
                        cell.rect.contains(local).then_some(())?;
                        let origin = Point::new(origin.x + cell.rect.x, origin.y + cell.rect.y);
                        nearest_child(&cell.children, origin, pointer.y)
                    }
                }?;
                let after = pointer.y >= bounds.y + bounds.height * 0.5;
                let boundary = index + usize::from(after);
                let to = boundary - usize::from(source_index < boundary);
                (to != source_index).then(|| ReorderDrop {
                    to,
                    guide: horizontal_guide(
                        bounds.x,
                        if after { bounds.bottom() } else { bounds.y },
                        bounds.width,
                    ),
                })
            }
            CanvasDragSource::TableRow { table_id, row } => {
                let (table, origin) = self.flow.table_rect_in_visible(table_id, visible)?;
                let bounds = Rect::new(origin.x, origin.y, table.total_width, table.total_height);
                bounds.contains(pointer).then_some(())?;
                let (to, y) = nearest_boundary(&table.row_heights, pointer.y - origin.y);
                (row < table.row_heights.len() && to != row && to != row + 1).then(|| ReorderDrop {
                    to,
                    guide: horizontal_guide(origin.x, origin.y + y, table.total_width),
                })
            }
            CanvasDragSource::TableColumn { table_id, col } => {
                let (table, origin) = self.flow.table_rect_in_visible(table_id, visible)?;
                let bounds = Rect::new(origin.x, origin.y, table.total_width, table.total_height);
                bounds.contains(pointer).then_some(())?;
                let (to, x) = nearest_boundary(&table.column_widths, pointer.x - origin.x);
                (col < table.column_widths.len() && to != col && to != col + 1).then(|| {
                    ReorderDrop {
                        to,
                        guide: Rect::new(origin.x + x - 1.0, origin.y, 2.0, table.total_height),
                    }
                })
            }
        }
    }

    fn schedule_canvas_drag_scroll(
        &mut self,
        position: GpuiPoint<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.canvas_drag_scroll_pending || self.edge_scroll_delta(position) == (0.0, 0.0) {
            return;
        }
        self.canvas_drag_scroll_pending = true;
        let entity = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            if let Some(view) = entity.upgrade() {
                view.update(cx, |view, cx| {
                    view.canvas_drag_scroll_pending = false;
                    if view.canvas_drag_allowed()
                        && let Some(drag) = &view.canvas_drag
                    {
                        let (delta_x, delta_y) = view.edge_scroll_delta(drag.position);
                        if delta_x != 0.0 || delta_y != 0.0 {
                            view.dispatch_command(RichCommand::ScrollBy { delta_x, delta_y }, cx);
                        }
                    }
                });
            }
        });
    }

    fn edge_scroll_delta(&self, position: GpuiPoint<Pixels>) -> (f32, f32) {
        let bounds = self.last_viewport_bounds;
        if !bounds.contains(&position) {
            return (0.0, 0.0);
        }
        let offset = position - bounds.origin;
        (
            edge_scroll(offset.x.into(), bounds.size.width.into()),
            edge_scroll(offset.y.into(), bounds.size.height.into()),
        )
    }

    pub(super) fn handle_external_drag_move(
        &mut self,
        event: &DragMoveEvent<ExternalPaths>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = self
            .last_viewport_bounds
            .contains(&event.event.position)
            .then_some(event.event.position);
        if self.external_drag_position != position {
            self.external_drag_position = position;
            cx.notify();
        }
    }

    pub(super) fn handle_external_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.external_drag_position.take().is_some() {
            cx.notify();
        }
        if !paths.paths().is_empty()
            && let Some((pos, _)) = self.file_drop_position(window.mouse_position(), window)
        {
            cx.emit(RichDocumentEvent::FilesDropped {
                paths: paths.paths().to_vec(),
                pos,
            });
        }
    }

    fn file_drop_position(
        &mut self,
        position: GpuiPoint<Pixels>,
        window: &Window,
    ) -> Option<(DocPos, Affinity)> {
        let viewport = self.viewport_bounds()?;
        viewport.contains(&position).then_some(())?;
        let point = self.window_point_to_canvas(position);
        let mut shaper = GpuiShaper::with_extensions(window, &self.extensions)
            .with_components(&self.document.components)
            .with_optional_font_resolver(self.font_resolver.as_deref())
            .with_ui_font_family(self.last_ui_font_family.clone());
        let hit = self.flow.hit_test_canvas(
            point,
            &self.document,
            viewport.size.width.into(),
            self.zoom,
            &mut shaper,
        )?;
        Some((hit.pos, hit.affinity))
    }
}

fn nearest_child(
    children: &[PlacedChildBlock<GpuiGlyphBackend>],
    origin: Point,
    y: f32,
) -> Option<(usize, Rect)> {
    nearest_block(
        children.iter().enumerate().map(|(index, child)| {
            (
                index,
                Rect::new(
                    origin.x + child.x,
                    origin.y + child.y,
                    child.layout.width,
                    child.layout.height,
                ),
            )
        }),
        y,
    )
}

fn nearest_block(blocks: impl Iterator<Item = (usize, Rect)>, y: f32) -> Option<(usize, Rect)> {
    blocks.min_by(|(_, left), (_, right)| {
        let distance = |rect: &Rect| (rect.y - y).max(y - rect.bottom()).max(0.0);
        distance(left).total_cmp(&distance(right))
    })
}

fn nearest_boundary(spans: &[f32], offset: f32) -> (usize, f32) {
    let mut boundary = 0.0;
    for (index, span) in spans.iter().enumerate() {
        if offset < boundary + span * 0.5 {
            return (index, boundary);
        }
        boundary += span;
    }
    (spans.len(), boundary)
}

fn horizontal_guide(x: f32, y: f32, width: f32) -> Rect {
    Rect::new(x, y - 1.0, width, 2.0)
}

fn edge_scroll(offset: f32, length: f32) -> f32 {
    let edge = (length * 0.25).min(36.0);
    if offset < edge {
        (1.0 - offset / edge) * 18.0
    } else if offset > length - edge {
        ((length - offset) / edge - 1.0) * 18.0
    } else {
        0.0
    }
}
