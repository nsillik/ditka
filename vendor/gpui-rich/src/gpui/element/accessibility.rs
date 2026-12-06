//! Projection of the virtualized canvas into GPUI's AccessKit tree.

use super::{GpuiGlyphBackend, TablePaintCells};
use crate::layout::block::{BlockLayout, BlockLayoutKind};
use crate::layout::flow::VisibleBlock;
use crate::layout::geometry::{Point, Rect};
use crate::layout::line::LineFragment;
use crate::model::block::{BlockId, Document, ListId};
use gpui_kit::{
    A11ySubtreeBuilder, Bounds, Pixels,
    accesskit::{self, Node, NodeId, Role},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum NodeKey {
    Block(BlockId),
    List(Option<BlockId>, ListId),
    CheckBox(BlockId),
    Link(BlockId, usize),
    Row(BlockId, usize),
    Cell(BlockId),
}

pub(super) struct SemanticNode {
    key: NodeKey,
    parent: Option<usize>,
    node: Node,
}

struct Projection<'a> {
    document: &'a Document,
    table_cells: &'a TablePaintCells,
    heading_collapse_overrides: &'a HashMap<BlockId, bool>,
    viewport: Rect,
    window_origin: Point,
    scale: f32,
    nodes: Vec<SemanticNode>,
    groups: HashMap<NodeKey, usize>,
}

pub(super) fn collect_visible_nodes(
    document: &Document,
    visible_blocks: &[VisibleBlock<GpuiGlyphBackend>],
    table_cells: &TablePaintCells,
    heading_collapse_overrides: &HashMap<BlockId, bool>,
    viewport: Bounds<Pixels>,
    scroll: Point,
    scale: f32,
) -> Vec<SemanticNode> {
    let mut projection = Projection {
        document,
        table_cells,
        heading_collapse_overrides,
        viewport: Rect::new(
            scroll.x,
            scroll.y,
            viewport.size.width.into(),
            viewport.size.height.into(),
        ),
        window_origin: Point::new(viewport.origin.x.into(), viewport.origin.y.into()),
        scale,
        nodes: Vec::new(),
        groups: HashMap::new(),
    };
    for visible in visible_blocks {
        projection.block(&visible.layout, Point::new(visible.x, visible.y), None);
    }
    projection.nodes
}

impl Projection<'_> {
    fn clip(&self, rect: Rect) -> Option<accesskit::Rect> {
        let left = rect.x.max(self.viewport.x);
        let top = rect.y.max(self.viewport.y);
        let right = rect.right().min(self.viewport.right());
        let bottom = rect.bottom().min(self.viewport.bottom());
        if left >= right || top >= bottom {
            return None;
        }
        let x = self.window_origin.x - self.viewport.x;
        let y = self.window_origin.y - self.viewport.y;
        Some(accesskit::Rect {
            x0: f64::from((x + left) * self.scale),
            y0: f64::from((y + top) * self.scale),
            x1: f64::from((x + right) * self.scale),
            y1: f64::from((y + bottom) * self.scale),
        })
    }

    fn push(
        &mut self,
        key: NodeKey,
        parent: Option<usize>,
        bounds: accesskit::Rect,
        mut node: Node,
    ) -> usize {
        node.set_bounds(bounds);
        let index = self.nodes.len();
        self.nodes.push(SemanticNode { key, parent, node });
        index
    }

    fn group(
        &mut self,
        key: NodeKey,
        parent: Option<usize>,
        bounds: accesskit::Rect,
        create: impl FnOnce() -> Node,
    ) -> usize {
        if let Some(&index) = self.groups.get(&key)
            && let Some(group) = self.nodes.get_mut(index)
        {
            let merged = group
                .node
                .bounds()
                .map_or(bounds, |previous| previous.union(bounds));
            group.node.set_bounds(merged);
            return index;
        }
        let index = self.push(key, parent, bounds, create());
        self.groups.insert(key, index);
        index
    }

    fn block(
        &mut self,
        layout: &BlockLayout<GpuiGlyphBackend>,
        origin: Point,
        parent: Option<usize>,
    ) {
        let Some(bounds) = self.clip(Rect::new(origin.x, origin.y, layout.width, layout.height))
        else {
            return;
        };
        let content = layout.content_origin();
        let text_origin = Point::new(origin.x + content.x, origin.y + content.y);
        if let Some(table) = layout.table_layout() {
            let index = self.push(
                NodeKey::Block(layout.id),
                parent,
                bounds,
                Node::new(Role::Table),
            );
            for cell in self.table_cells.iter(layout.id, table) {
                let rect = cell.rect.translate(text_origin.x, text_origin.y);
                let Some(bounds) = self.clip(rect) else {
                    continue;
                };
                let row = self.group(
                    NodeKey::Row(layout.id, cell.row),
                    Some(index),
                    bounds,
                    || {
                        let mut row = Node::new(Role::Row);
                        row.set_row_index(cell.row);
                        row
                    },
                );
                let mut node = Node::new(if cell.is_header {
                    Role::ColumnHeader
                } else {
                    Role::Cell
                });
                node.set_column_index(cell.col);
                node.set_column_span(usize::from(cell.colspan));
                node.set_row_span(usize::from(cell.rowspan));
                let cell_index = self.push(NodeKey::Cell(cell.cell_id), Some(row), bounds, node);
                for child in &cell.children {
                    self.block(
                        &child.layout,
                        Point::new(rect.x + child.x, rect.y + child.y),
                        Some(cell_index),
                    );
                }
            }
        } else if let Some(children) = layout.children() {
            for child in children {
                self.block(
                    &child.layout,
                    Point::new(origin.x + child.x, origin.y + child.y),
                    parent,
                );
            }
        } else if let Some(paragraph) = layout.paragraph()
            && let Some(block) = self.document.find_block(layout.id)
            && let Some(inline) = block.kind.inline_content()
        {
            let mut parent = parent;
            let mut node = match &layout.kind {
                BlockLayoutKind::Heading {
                    level, collapsed, ..
                } => {
                    let mut node = Node::new(Role::Heading);
                    node.set_level(usize::from(*level));
                    let collapsed = self
                        .heading_collapse_overrides
                        .get(&layout.id)
                        .copied()
                        .unwrap_or(*collapsed);
                    node.set_expanded(!collapsed);
                    node
                }
                BlockLayoutKind::ListItem { .. } => {
                    if let Some(list) = block.kind.list_item_data() {
                        let cell =
                            parent
                                .and_then(|index| self.nodes.get(index))
                                .and_then(|node| match node.key {
                                    NodeKey::Cell(id) => Some(id),
                                    _ => None,
                                });
                        parent = Some(self.group(
                            NodeKey::List(cell, list.list_id),
                            parent,
                            bounds,
                            || Node::new(Role::List),
                        ));
                    }
                    Node::new(Role::ListItem)
                }
                _ => Node::new(Role::Paragraph),
            };
            node.set_label(inline.text.as_str());
            let index = self.push(NodeKey::Block(layout.id), parent, bounds, node);
            if let BlockLayoutKind::ListItem {
                checked: Some(checked),
                checkbox_rect: Some(rect),
                ..
            } = &layout.kind
                && let Some(bounds) = self.clip(rect.translate(origin.x, origin.y))
            {
                let mut checkbox = Node::new(Role::CheckBox);
                checkbox.set_label(inline.text.as_str());
                checkbox.set_toggled((*checked).into());
                self.push(NodeKey::CheckBox(layout.id), Some(index), bounds, checkbox);
            }
            let top = self.viewport.y - text_origin.y;
            let start = paragraph
                .lines
                .partition_point(|line| line.rect.bottom() <= top);
            for line in &paragraph.lines[start..] {
                let y = text_origin.y + line.rect.y;
                if y >= self.viewport.bottom() {
                    break;
                }
                for fragment in &line.fragments {
                    let LineFragment::Text(fragment) = fragment else {
                        continue;
                    };
                    for decoration in &fragment.decorations {
                        let Some(link) = &decoration.link else {
                            continue;
                        };
                        let range = &decoration.doc_range;
                        let start = range.start.max(fragment.doc_range.start);
                        let end = range.end.min(fragment.doc_range.end);
                        let Some(label) = inline.text.get(range.clone()).filter(|_| start < end)
                        else {
                            continue;
                        };
                        let first = fragment.local_x_for_byte(start);
                        let last = fragment.local_x_for_byte(end);
                        let rect = Rect::new(
                            text_origin.x + fragment.x + first.min(last),
                            y,
                            (last - first).abs(),
                            line.rect.height,
                        );
                        if let Some(bounds) = self.clip(rect) {
                            self.group(
                                NodeKey::Link(layout.id, range.start),
                                Some(index),
                                bounds,
                                || {
                                    let mut node = Node::new(Role::Link);
                                    node.set_label(label);
                                    node.set_url(link.href.as_str());
                                    node
                                },
                            );
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn project_visible_nodes(
    builder: &mut A11ySubtreeBuilder<'_>,
    nodes: Vec<SemanticNode>,
) {
    if nodes.is_empty() {
        return;
    }
    let mut root = builder.parent_node().children().to_vec();
    let ids: Vec<_> = nodes
        .iter()
        .map(|node| builder.synthetic_node_id(node.key))
        .collect();
    let mut children: Vec<Vec<NodeId>> = (0..nodes.len()).map(|_| Vec::new()).collect();
    for (node, &id) in nodes.iter().zip(&ids) {
        if let Some(siblings) = node.parent.and_then(|index| children.get_mut(index)) {
            siblings.push(id);
        } else {
            root.push(id);
        }
    }
    for ((entry, id), children) in nodes.into_iter().zip(ids).zip(children) {
        if !children.is_empty() {
            let mut node = entry.node;
            node.set_children(children);
            builder.push_child(id, node);
        } else {
            builder.push_child(id, entry.node);
        }
    }
    // GPUI registers synthetic nodes as direct children. Keep those registrations,
    // but replace the document's child list so list and table roles have real descendants.
    builder.parent_node().set_children(root);
}
