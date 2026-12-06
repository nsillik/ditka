//! Custom GPUI [`Element`] implementing virtualized non-paginated 6-layer rich text painting.

use crate::gpui::asset::{ImageAssetError, LoadedAsset};
use crate::gpui::extension::{
    BlockCallbackResult, CustomRenderOutput, DirectPaintCallback, ErasedBlockRenderContext,
    ErasedBlockRenderer, ErasedInlineRenderContext, ErasedInlineRenderer, ExtensionDiagnostic,
    ExtensionNodeTarget, ExtensionRegistry, InlineCallbackResult,
};
use crate::gpui::overlay::{
    OverlayAnchor, OverlayId, OverlayOffscreenBehavior, OverlayPlacement, OverlayRenderContext,
    OverlayRenderFn, OverlayZLayer, is_anchor_visible_in_viewport, is_pointer_in_hover_bridge,
    resolve_overlay_origin,
};
use crate::gpui::shaper::{GpuiGlyphBackend, GpuiShaper, rgba_to_hsla};
use crate::gpui::theme::{RichTheme, ScrollbarVisibility};
use crate::gpui::view::{
    ActiveSmartChipPopover, DropdownMenuRenderer, ImageResizeCorner, ImePreedit, RichDocumentView,
    SmartChipPopoverContext, SmartChipPopoverRenderer, image_resize_handle_rects,
};
use crate::layout::block::{BlockLayout, BlockLayoutKind, TableCellLayout, TableLayout};
use crate::layout::flow::{HorizontalMetrics, VisibleBlock, resolve_horizontal_metrics};
use crate::layout::geometry::{Insets, Rect, pt_to_px};
use crate::layout::line::{InlineBoxFragment, LineFragment, ParagraphLayout, TextFragment};
use crate::model::block::{BlockId, BlockShapeKind};
use crate::model::decoration::{
    DecorationContext, DecorationWriter, InlineDecoration, OverlayDecorationKind,
};
use crate::model::inline::{ChipKind, ImageAssetId, InlineObject, InlineObjectId};
use crate::model::payload::CustomPayload;
use crate::model::selection::{Affinity, DocumentSelection};
use crate::model::style::{RgbaColor, SharedStr, UnderlineKind};
use gpui_kit::{
    AnyElement, App, AvailableSpace, BorderStyle, Bounds, ClipboardItem, ContentMask, Corners,
    CursorStyle, Edges, Element, ElementId, ElementInputHandler, Entity, FocusHandle,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, InteractiveElement,
    IntoElement, LayoutId, Length, MouseButton, MouseMoveEvent, ParentElement, Pixels, Point,
    SharedString, StrikethroughStyle, Style, Styled, TextRun, UnderlineStyle, Window, div, fill,
    outline, point, px, quad, size,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Weak};

mod accessibility;
mod paint;

use paint::{
    build_smart_chip_popover_element, collect_pending_custom_nodes, paint_block_chrome,
    paint_block_foreground, paint_block_inline_backgrounds, paint_decoration_overlay,
    paint_ime_preedit, paint_selected_image_handles, paint_small_label,
};

const OVERSCAN_PX: f32 = 300.0;

type GpuiTableLayout = TableLayout<GpuiGlyphBackend>;
pub(super) type TablePaintCache = HashMap<BlockId, TablePaintIndex>;

#[derive(Default)]
struct TablePaintCells(HashMap<BlockId, Vec<usize>>);

impl TablePaintCells {
    fn iter<'a>(
        &'a self,
        id: BlockId,
        table: &'a GpuiTableLayout,
    ) -> impl Iterator<Item = &'a TableCellLayout<GpuiGlyphBackend>> {
        self.0
            .get(&id)
            .into_iter()
            .flatten()
            .map(|&index| &table.cells[index])
    }
}

pub(super) struct TablePaintIndex {
    layout: Weak<BlockLayout<GpuiGlyphBackend>>,
    leaves: usize,
    bounds: Vec<(f32, f32)>,
}

impl TablePaintIndex {
    fn new(layout: &Arc<BlockLayout<GpuiGlyphBackend>>, table: &GpuiTableLayout) -> Self {
        let leaves = table.cells.len().next_power_of_two();
        let mut bounds = vec![(f32::INFINITY, f32::NEG_INFINITY); 2 * leaves];
        for (bounds, cell) in bounds[leaves..].iter_mut().zip(&table.cells) {
            *bounds = if cell.rect.y.is_finite()
                && cell.rect.bottom().is_finite()
                && cell
                    .children
                    .iter()
                    .all(|child| block_paint_fits_cell(&child.layout, child.y, cell.rect.height))
            {
                (cell.rect.y, cell.rect.bottom())
            } else {
                (f32::NEG_INFINITY, f32::INFINITY)
            };
        }
        // Subtree bounds prune offscreen cells even when a long rowspan crosses many rows.
        for node in (1..leaves).rev() {
            let (left_top, left_bottom) = bounds[2 * node];
            let (right_top, right_bottom) = bounds[2 * node + 1];
            bounds[node] = (left_top.min(right_top), left_bottom.max(right_bottom));
        }
        Self {
            layout: Arc::downgrade(layout),
            leaves,
            bounds,
        }
    }

    fn collect(&self, node: usize, min_y: f32, max_y: f32, cells: &mut Vec<usize>) {
        let (top, bottom) = self.bounds[node];
        if top > bottom || top > max_y || bottom < min_y {
            return;
        }
        if node >= self.leaves {
            cells.push(node - self.leaves);
        } else {
            self.collect(2 * node, min_y, max_y, cells);
            self.collect(2 * node + 1, min_y, max_y, cells);
        }
    }
}

fn block_paint_fits_cell(
    layout: &BlockLayout<GpuiGlyphBackend>,
    top: f32,
    cell_height: f32,
) -> bool {
    if !(top >= 0.0 && top + layout.height <= cell_height + 0.01) {
        return false;
    }
    let paragraph = match &layout.kind {
        BlockLayoutKind::Paragraph(paragraph)
        | BlockLayoutKind::Heading { paragraph, .. }
        | BlockLayoutKind::ListItem { paragraph, .. }
        | BlockLayoutKind::CodeBlock { paragraph, .. } => paragraph,
        BlockLayoutKind::Blockquote { children, .. } => {
            return children
                .iter()
                .all(|child| block_paint_fits_cell(&child.layout, top + child.y, cell_height));
        }
        BlockLayoutKind::HorizontalRule { .. } => return true,
        // A hosted renderer or nested table can paint outside its measured block.
        _ => return false,
    };
    let content_y = top + layout.content_origin().y;
    paragraph.lines.iter().all(|line| {
        line.fragments.iter().all(|fragment| match fragment {
            LineFragment::Text(text) => {
                let baseline = content_y + line.baseline_y - text.baseline_shift_px;
                let extent = (2.0 * text.font_size_px).max(text.ascent.max(text.descent));
                baseline - extent >= -OVERSCAN_PX && baseline + extent <= cell_height + OVERSCAN_PX
            }
            LineFragment::InlineBox(inline) => {
                let rect = line.inline_box_rect(inline);
                !matches!(&inline.object, InlineObject::Custom { .. })
                    && content_y + rect.y >= 0.0
                    && content_y + rect.bottom() <= cell_height + 0.01
            }
            LineFragment::Tab(_) => true,
        })
    })
}

struct TablePaintViewport<'a> {
    cache: &'a mut TablePaintCache,
    cells: TablePaintCells,
    min_y: f32,
    max_y: f32,
    zoom: f32,
}

impl TablePaintViewport<'_> {
    fn prepare(
        &mut self,
        layout: &Arc<BlockLayout<GpuiGlyphBackend>>,
        table: &GpuiTableLayout,
        origin_y: f32,
    ) -> Vec<usize> {
        let index = self
            .cache
            .entry(layout.id)
            .or_insert_with(|| TablePaintIndex::new(layout, table));
        if !std::ptr::eq(index.layout.as_ptr(), Arc::as_ptr(layout)) {
            *index = TablePaintIndex::new(layout, table);
        }
        let border = pt_to_px(table.border_style.width_pt, self.zoom).max(1.0);
        let mut cells = Vec::new();
        index.collect(
            1,
            self.min_y - origin_y - border,
            self.max_y - origin_y + border,
            &mut cells,
        );
        cells
    }

    fn finish(self) -> TablePaintCells {
        self.cache.retain(|id, _| self.cells.0.contains_key(id));
        self.cells
    }
}
fn visit_visible_decoration_blocks(
    layout: &BlockLayout<GpuiGlyphBackend>,
    x: f32,
    y: f32,
    vertical: std::ops::Range<f32>,
    table_cells: &TablePaintCells,
    visit: &mut impl FnMut(&BlockLayout<GpuiGlyphBackend>, f32, f32),
) {
    if y + layout.height < vertical.start || y > vertical.end {
        return;
    }
    visit(layout, x, y);
    if let Some(children) = layout.children() {
        for child in children {
            visit_visible_decoration_blocks(
                &child.layout,
                x + child.x,
                y + child.y,
                vertical.clone(),
                table_cells,
                visit,
            );
        }
    } else if let Some(table) = layout.table_layout() {
        let content = layout.content_origin();
        for cell in table_cells.iter(layout.id, table) {
            for child in &cell.children {
                visit_visible_decoration_blocks(
                    &child.layout,
                    x + content.x + cell.rect.x + child.x,
                    y + content.y + cell.rect.y + child.y,
                    vertical.clone(),
                    table_cells,
                    visit,
                );
            }
        }
    }
}

/// Custom GPUI element painting the continuous non-paginated document canvas.
pub struct RichDocumentElement {
    view: Entity<RichDocumentView>,
}

impl RichDocumentElement {
    /// Creates a document canvas element bound to `view`.
    pub fn new(view: Entity<RichDocumentView>) -> Self {
        Self { view }
    }
}



/// Prepaint payload for painting an empty-document placeholder prompt on Layer 4.
struct PrepaintPlaceholder {
    text: SharedString,
    x: f32,
    y: f32,
    font_size_px: f32,
}

struct PrepaintBlockDecoration {
    block_id: BlockId,
    rect: Rect,
    highlight: Option<RgbaColor>,
    outline: Option<RgbaColor>,
    placeholder: Option<PrepaintPlaceholder>,
    gutter: Option<(Rect, String)>,
}

/// Prepaint payload for painting an ephemeral IME preedit composition overlay on Layer 5.
struct PrepaintPreedit {
    preedit: ImePreedit,
    anchor_rect: Rect,
    font_size_px: f32,
}

/// Resolved Layer 5 overlay from a [`crate::model::decoration::DecorationProvider`].
enum PrepaintDecorationOverlay {
    GhostText {
        anchor_rect: Rect,
        font_size_px: f32,
        text: String,
        color: Option<RgbaColor>,
    },
    RemoteCaret {
        caret_rect: Rect,
        color: RgbaColor,
        label: Option<String>,
    },
}

struct PendingCustomBlock {
    block_id: BlockId,
    shape: BlockShapeKind,
    kind: SharedStr,
    data: CustomPayload,
    canvas_rect: Rect,
    chrome: Insets,
    is_chrome: bool,
    renderer: Rc<dyn ErasedBlockRenderer>,
}

struct PendingCustomInline {
    block_id: BlockId,
    object_id: InlineObjectId,
    kind: SharedStr,
    data: CustomPayload,
    canvas_rect: Rect,
    font_size_pt: f32,
    text_color: RgbaColor,
    renderer: Rc<dyn ErasedInlineRenderer>,
}

enum PrepaintedCustomChrome {
    Element(Bounds<Pixels>, AnyElement),
    DirectPaint(Bounds<Pixels>, DirectPaintCallback),
}

struct SelectedImageOverlay {
    canvas_rect: Rect,
    preview_rect: Option<Rect>,
    preview_label: Option<String>,
}

struct ColumnDividerGuide {
    canvas_x: f32,
    table_y: f32,
    table_height: f32,
    dragging: bool,
}

fn table_row_rect(
    table: &GpuiTableLayout,
    origin: crate::layout::geometry::Point,
    row: usize,
) -> Option<Rect> {
    let height = *table.row_heights.get(row)?;
    let y = table.row_heights.iter().take(row).sum::<f32>();
    Some(Rect::new(origin.x, origin.y + y, table.total_width, height))
}

fn table_column_rect(
    table: &GpuiTableLayout,
    origin: crate::layout::geometry::Point,
    col: usize,
) -> Option<Rect> {
    let width = *table.column_widths.get(col)?;
    let x = table.column_widths.iter().take(col).sum::<f32>();
    Some(Rect::new(origin.x + x, origin.y, width, table.total_height))
}

fn table_cell_rect(
    table: &GpuiTableLayout,
    origin: crate::layout::geometry::Point,
    row: usize,
    col: usize,
) -> Option<Rect> {
    let cell = table.cells.iter().find(|cell| {
        cell.row <= row
            && row < cell.row + usize::from(cell.rowspan)
            && cell.col <= col
            && col < cell.col + usize::from(cell.colspan)
    })?;
    Some(cell.rect.translate(origin.x, origin.y))
}

struct PendingAnchoredOverlay {
    id: OverlayId,
    z_layer: OverlayZLayer,
    anchor_rect: Rect,
    placement: OverlayPlacement,
    hover_bridge: bool,
    render: OverlayRenderFn,
}

struct BlockChromeControls {
    heading_chevrons: bool,
    heading_collapse_overrides: Arc<HashMap<BlockId, bool>>,
    code_copy: bool,
    code_language: bool,
    hovered_code_language: Option<BlockId>,
    copied_code_block: Option<BlockId>,
}

/// Prepaint payload passed from `Element::prepaint` into `Element::paint`.
pub struct RichPrepaintState {
    visible_blocks: Vec<VisibleBlock<GpuiGlyphBackend>>,
    table_paint_cells: TablePaintCells,
    accessibility_nodes: Vec<accessibility::SemanticNode>,
    selection_rects: Vec<Rect>,
    search_match_highlights: Vec<(Rect, bool)>,
    decoration_highlights: Vec<(Rect, RgbaColor)>,
    block_decorations: Vec<PrepaintBlockDecoration>,
    block_inline_decorations: HashMap<BlockId, Vec<InlineDecoration>>,
    decoration_overlays: Vec<PrepaintDecorationOverlay>,
    image_assets: HashMap<ImageAssetId, LoadedAsset>,
    selected_image_overlay: Option<SelectedImageOverlay>,
    column_divider_guide: Option<ColumnDividerGuide>,
    reorder_guide: Option<Rect>,
    file_drop_caret: Option<Rect>,
    handled_custom_blocks: HashSet<BlockId>,
    handled_custom_inlines: HashSet<(BlockId, InlineObjectId)>,
    chrome_custom_nodes: HashMap<BlockId, PrepaintedCustomChrome>,
    hosted_custom_elements: Vec<(Bounds<Pixels>, AnyElement)>,
    direct_custom_paints: Vec<(Bounds<Pixels>, DirectPaintCallback)>,
    placeholder: Option<PrepaintPlaceholder>,
    caret_rect: Option<Rect>,
    preedit_overlay: Option<PrepaintPreedit>,
    scroll_x: f32,
    scroll_y: f32,
    total_height: f32,
    horizontal: HorizontalMetrics,
    zoom: f32,
    debug_overlay: bool,
    chrome_controls: BlockChromeControls,
    hover_bridges: Vec<(OverlayId, Rect, Rect)>,
    editable: bool,
    focused: bool,
    focus_handle: FocusHandle,
    theme: RichTheme,
    cursor_style: CursorStyle,
    hitbox: Hitbox,
}

impl Element for RichDocumentElement {
    type RequestLayoutState = ();
    type PrepaintState = RichPrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("rich-document-canvas".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<gpui_kit::Role> {
        Some(gpui_kit::Role::Document)
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder<'_>,
    ) {
        accessibility::project_visible_nodes(
            builder,
            std::mem::take(&mut prepaint.accessibility_nodes),
        );
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = Length::Definite(gpui_kit::relative(1.0));
        style.size.height = Length::Definite(gpui_kit::relative(1.0));
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let viewport_width: f32 = bounds.size.width.into();
        let viewport_height: f32 = bounds.size.height.into();

        let (
            visible_blocks,
            table_paint_cells,
            accessibility_nodes,
            selection_rects,
            search_match_highlights,
            decoration_highlights,
            block_decorations,
            block_inline_decorations,
            decoration_overlays,
            image_assets,
            selected_image_overlay,
            column_divider_guide,
            reorder_guide,
            file_drop_caret,
            pending_chip_popover,
            smart_chip_popover_renderer,
            dropdown_menu_renderer,
            pending_overlays,
            pending_custom_blocks,
            pending_custom_inlines,
            placeholder,
            caret_rect,
            preedit_overlay,
            scroll_x,
            scroll_y,
            total_height,
            horizontal,
            zoom,
            debug_overlay,
            chrome_controls,
            editable,
            focused,
            focus_handle,
            theme,
            cursor_style,
        ) = self.view.update(cx, |view, cx| {
            let policy = view.policy();
            view.last_viewport_bounds = bounds;
            let focused = view.focus_handle.is_focused(window);
            view.sync_focus_state(focused, cx);
            view.refresh_source_reveal();

            let horizontal =
                resolve_horizontal_metrics(viewport_width, &view.document.config, view.zoom);
            let max_scroll_x = (horizontal.canvas_width - viewport_width).max(0.0);
            view.scroll_x = view.scroll_x.clamp(0.0, max_scroll_x);

            let pending_reveal = view.pending_reveal.take();
            let anchor = if pending_reveal.is_none() {
                view.flow.capture_anchor(view.scroll_y)
            } else {
                None
            };
            let theme = view.active_theme(cx);
            if view.last_ui_font_family != theme.ui.font_family {
                view.last_ui_font_family = theme.ui.font_family.clone();
                view.flow.invalidate_all();
            }
            let mut shaper = GpuiShaper::with_extensions(window, &view.extensions)
                .with_components(&view.document.components)
                .with_optional_font_resolver(view.font_resolver.as_deref())
                .with_ui_font_family(theme.ui.font_family.clone());
            if let Some(pos) = pending_reveal {
                if viewport_width <= 1.0 || viewport_height <= 1.0 {
                    view.pending_reveal = Some(pos);
                } else if let Some(rect) = view.flow.measure_caret_rect(
                    &view.document,
                    &pos,
                    Affinity::Downstream,
                    viewport_width,
                    view.zoom,
                    &mut shaper,
                ) {
                    let max_y = (view.flow.total_height() - viewport_height).max(0.0);
                    if rect.x < view.scroll_x {
                        view.scroll_x = rect.x.clamp(0.0, max_scroll_x);
                    } else if rect.right() > view.scroll_x + viewport_width {
                        view.scroll_x = (rect.right() - viewport_width).clamp(0.0, max_scroll_x);
                    }
                    if rect.y < view.scroll_y {
                        view.scroll_y = rect.y.clamp(0.0, max_y);
                    } else if rect.bottom() > view.scroll_y + viewport_height {
                        view.scroll_y = (rect.bottom() - viewport_height).clamp(0.0, max_y);
                    }
                }
            }
            let visible = view.flow.layout_visible_blocks(
                &view.document,
                view.scroll_y,
                viewport_width,
                viewport_height,
                OVERSCAN_PX,
                view.zoom,
                &mut shaper,
            );

            if let Some(captured) = anchor {
                view.scroll_y = view.flow.restore_anchor(captured, viewport_height);
            } else {
                let max_scroll_y = (view.flow.total_height() - viewport_height).max(0.0);
                view.scroll_y = view.scroll_y.clamp(0.0, max_scroll_y);
            }

            let selection_rects = view
                .selection
                .as_ref()
                .map(|selection| view.flow.selection_rects_for_visible(selection, &visible))
                .unwrap_or_default();
            let mut pending_custom_blocks = Vec::new();
            let mut pending_custom_inlines = Vec::new();
            let mut visible_image_ids: HashSet<ImageAssetId> = HashSet::new();
            let mut table_viewport = TablePaintViewport {
                cache: &mut view.table_paint_cache,
                cells: TablePaintCells::default(),
                min_y: view.scroll_y - OVERSCAN_PX,
                max_y: view.scroll_y + viewport_height + OVERSCAN_PX,
                zoom: view.zoom,
            };
            for entry in &visible {
                collect_pending_custom_nodes(
                    &entry.layout,
                    entry.x,
                    entry.y,
                    &view.extensions,
                    &mut pending_custom_blocks,
                    &mut pending_custom_inlines,
                    &mut visible_image_ids,
                    &mut table_viewport,
                );
            }
            let table_paint_cells = table_viewport.finish();
            let accessibility_nodes = if window.is_a11y_active() {
                let clipped = bounds.intersect(&window.content_mask().bounds);
                accessibility::collect_visible_nodes(
                    &view.document,
                    &visible,
                    &table_paint_cells,
                    view.flow.heading_collapse_overrides(),
                    clipped,
                    crate::layout::geometry::Point::new(
                        view.scroll_x + f32::from(clipped.origin.x - bounds.origin.x),
                        view.scroll_y + f32::from(clipped.origin.y - bounds.origin.y),
                    ),
                    window.scale_factor(),
                )
            } else {
                Vec::new()
            };

            let mut search_match_highlights = Vec::new();
            let mut decoration_highlights = Vec::new();
            let mut block_decorations = Vec::new();
            let mut block_inline_decorations: HashMap<BlockId, Vec<InlineDecoration>> =
                HashMap::new();
            let mut decoration_overlays = Vec::new();

            if !view.decoration_providers.is_empty() || !view.navigation.search.matches.is_empty() {
                let min_y = view.scroll_y - OVERSCAN_PX;
                let max_y = view.scroll_y + viewport_height + OVERSCAN_PX;
                let stylesheet = view.effective_stylesheet();
                let gutter_width = pt_to_px(
                    view.chrome_metrics().decoration_gutter_pt.max(0.0),
                    view.zoom,
                );
                let mut collect = |layout: &BlockLayout<GpuiGlyphBackend>, x: f32, y: f32| {
                    let block_id = layout.id;
                    let paragraph = layout.paragraph();
                    let content = layout.content_origin();
                    let (text_x, text_y) = (x + content.x, y + content.y);
                    if let Some(paragraph) = paragraph {
                        for (match_range, is_active) in view.navigation.matches_in_block(block_id) {
                            for rect in paragraph.selection_rects(match_range, false) {
                                search_match_highlights
                                    .push((rect.translate(text_x, text_y), is_active));
                            }
                        }
                    }
                    if view.decoration_providers.is_empty() {
                        return;
                    }
                    let Some(block) = view.document.find_block(block_id) else {
                        return;
                    };
                    let mut writer = DecorationWriter::new(block);
                    let context = DecorationContext {
                        document: &view.document,
                        block,
                        selection: view.selection.as_ref(),
                    };
                    for (_, provider) in &view.decoration_providers {
                        provider.collect_decorations(&context, &mut writer);
                    }
                    let mut aggregated = writer.finish();
                    if aggregated.is_empty() {
                        return;
                    }

                    let block_font_pt = block
                        .style
                        .resolved_base_text(&stylesheet, &view.document.config.default_style)
                        .font_size_pt;
                    let font_size_px = pt_to_px(block_font_pt, view.zoom).max(10.0);
                    if let Some(chrome) = aggregated.block.take() {
                        let first_line = paragraph.and_then(|paragraph| paragraph.lines.first());
                        let label_y = text_y + first_line.map_or(0.0, |line| line.rect.y);
                        let placeholder = chrome
                            .empty_placeholder
                            .filter(|_| {
                                !view
                                    .ime_preedit
                                    .as_ref()
                                    .is_some_and(|preedit| preedit.block_id == block_id)
                            })
                            .map(|text| PrepaintPlaceholder {
                                text: text.into(),
                                x: text_x + first_line.map_or(0.0, |line| line.rect.x),
                                y: label_y,
                                font_size_px,
                            });
                        block_decorations.push(PrepaintBlockDecoration {
                            block_id,
                            rect: Rect::new(x, y, layout.width, layout.height),
                            highlight: chrome.highlight,
                            outline: chrome.outline,
                            placeholder,
                            gutter: chrome.gutter_label.filter(|_| gutter_width > 0.0).map(
                                |label| {
                                    (
                                        Rect::new(
                                            x - gutter_width,
                                            label_y,
                                            gutter_width,
                                            font_size_px * 1.25,
                                        ),
                                        label,
                                    )
                                },
                            ),
                        });
                    }
                    let Some(paragraph) = paragraph else {
                        return;
                    };

                    aggregated
                        .inline
                        .sort_by_key(|decoration| decoration.priority);

                    for inline_decoration in &aggregated.inline {
                        if let Some(background) = inline_decoration.background {
                            for rect in paragraph.selection_rects(inline_decoration.range(), false)
                            {
                                decoration_highlights
                                    .push((rect.translate(text_x, text_y), background));
                            }
                        }
                    }

                    let foreground_or_line: Vec<InlineDecoration> = aggregated
                        .inline
                        .into_iter()
                        .filter(|decoration| {
                            decoration.foreground.is_some()
                                || decoration.underline.is_some()
                                || decoration.strikethrough
                        })
                        .collect();
                    if !foreground_or_line.is_empty() {
                        block_inline_decorations.insert(block_id, foreground_or_line);
                    }

                    for overlay in aggregated.overlays {
                        let offset = overlay.offset().get();
                        let affinity = overlay.affinity();
                        match overlay.kind() {
                            OverlayDecorationKind::GhostText { text, color } => {
                                let anchor_rect = paragraph
                                    .caret_rect(offset, affinity)
                                    .translate(text_x, text_y);
                                decoration_overlays.push(PrepaintDecorationOverlay::GhostText {
                                    anchor_rect,
                                    font_size_px,
                                    text: text.clone(),
                                    color: *color,
                                });
                            }
                            OverlayDecorationKind::RemoteCaret { color, label } => {
                                let caret_rect = paragraph
                                    .caret_rect(offset, affinity)
                                    .translate(text_x, text_y);
                                decoration_overlays.push(PrepaintDecorationOverlay::RemoteCaret {
                                    caret_rect,
                                    color: *color,
                                    label: label.clone(),
                                });
                            }
                        }
                    }
                };
                for block in &visible {
                    visit_visible_decoration_blocks(
                        &block.layout,
                        block.x,
                        block.y,
                        min_y..max_y,
                        &table_paint_cells,
                        &mut collect,
                    );
                }
            }

            if let Some((preview_block_id, preview_offset, preview_affinity, preview_text)) =
                view.active_completion_inline_preview()
                && let Some(preview_pos) = view
                    .document
                    .doc_pos_for_block(preview_block_id, preview_offset)
                && let Some(anchor_rect) =
                    view.flow
                        .caret_rect_in_visible(&preview_pos, preview_affinity, &visible)
            {
                let block_font_pt = view
                    .document
                    .find_block(preview_block_id)
                    .map(|block| {
                        block
                            .style
                            .resolved_base_text(
                                &view.effective_stylesheet(),
                                &view.document.config.default_style,
                            )
                            .font_size_pt
                    })
                    .unwrap_or(view.document.config.default_style.font_size_pt);
                decoration_overlays.push(PrepaintDecorationOverlay::GhostText {
                    anchor_rect,
                    font_size_px: pt_to_px(block_font_pt, view.zoom).max(10.0),
                    text: preview_text,
                    color: None,
                });
            }

            let mut image_assets = HashMap::new();
            for asset_id in visible_image_ids {
                if let Some(loaded) = view.resolve_or_request_image(&asset_id, cx) {
                    image_assets.insert(asset_id, loaded);
                }
            }

            let selected_image_overlay = if policy.can_resize_images() {
                view.selected_image.and_then(|selected| {
                    let canvas_rect = view.flow.inline_object_rect_in_visible(
                        selected.block_id,
                        selected.object_id,
                        &visible,
                    )?;
                    let (preview_rect, preview_label) = match view.image_resize_drag.as_ref() {
                        Some(drag)
                            if drag.block_id == selected.block_id
                                && drag.object_id == selected.object_id =>
                        {
                            let new_w = pt_to_px(drag.current_width_pt, view.zoom);
                            let new_h = pt_to_px(drag.current_height_pt, view.zoom);
                            let rect = match drag.corner {
                                ImageResizeCorner::TopLeft => Rect::new(
                                    canvas_rect.right() - new_w,
                                    canvas_rect.bottom() - new_h,
                                    new_w,
                                    new_h,
                                ),
                                ImageResizeCorner::TopRight => Rect::new(
                                    canvas_rect.x,
                                    canvas_rect.bottom() - new_h,
                                    new_w,
                                    new_h,
                                ),
                                ImageResizeCorner::BottomLeft => Rect::new(
                                    canvas_rect.right() - new_w,
                                    canvas_rect.y,
                                    new_w,
                                    new_h,
                                ),
                                ImageResizeCorner::BottomRight => {
                                    Rect::new(canvas_rect.x, canvas_rect.y, new_w, new_h)
                                }
                            };
                            let label = format!(
                                "{} × {} pt",
                                drag.current_width_pt.round() as i32,
                                drag.current_height_pt.round() as i32
                            );
                            (Some(rect), Some(label))
                        }
                        _ => (None, None),
                    };
                    Some(SelectedImageOverlay {
                        canvas_rect,
                        preview_rect,
                        preview_label,
                    })
                })
            } else {
                None
            };

            let column_divider_guide = if let Some(drag) = view.table_column_drag.as_ref() {
                Some(ColumnDividerGuide {
                    canvas_x: drag.current_divider_x,
                    table_y: drag.table_y,
                    table_height: drag.table_height,
                    dragging: true,
                })
            } else {
                view.hovered_column_divider
                    .as_ref()
                    .map(|hit| ColumnDividerGuide {
                        canvas_x: hit.divider_x,
                        table_y: hit.table_y,
                        table_height: hit.table_height,
                        dragging: false,
                    })
            };

            let pending_chip_popover = view.active_chip_popover.as_ref().and_then(|popover| {
                let anchor_rect = view.flow.inline_object_rect_in_visible(
                    popover.block_id,
                    popover.object_id,
                    &visible,
                )?;
                Some((popover.clone(), anchor_rect))
            });

            let preedit_overlay = view.ime_preedit.as_ref().and_then(|preedit| {
                let anchor_pos = view
                    .document
                    .doc_pos_for_block(preedit.block_id, preedit.replace_range.start)?;
                let anchor_rect =
                    view.flow
                        .caret_rect_in_visible(&anchor_pos, Affinity::Downstream, &visible)?;
                let block_font_pt = view
                    .document
                    .find_block(preedit.block_id)
                    .map(|block| {
                        block
                            .style
                            .resolved_base_text(
                                &view.effective_stylesheet(),
                                &view.document.config.default_style,
                            )
                            .font_size_pt
                    })
                    .unwrap_or(view.document.config.default_style.font_size_pt);
                Some(PrepaintPreedit {
                    preedit: preedit.clone(),
                    anchor_rect,
                    font_size_px: pt_to_px(block_font_pt, view.zoom).max(10.0),
                })
            });

            let caret_anchor_rect = match &view.selection {
                Some(DocumentSelection::Text {
                    focus, affinity, ..
                }) => view.flow.caret_rect_in_visible(focus, *affinity, &visible),
                _ => None,
            };

            let selection_anchor_rect = if let Some(first) = selection_rects.first() {
                let mut min_x = first.x;
                let mut min_y = first.y;
                let mut max_x = first.right();
                let mut max_y = first.bottom();
                for rect in selection_rects.iter().skip(1) {
                    min_x = min_x.min(rect.x);
                    min_y = min_y.min(rect.y);
                    max_x = max_x.max(rect.right());
                    max_y = max_y.max(rect.bottom());
                }
                Some(Rect::new(
                    min_x,
                    min_y,
                    (max_x - min_x).max(0.0),
                    (max_y - min_y).max(0.0),
                ))
            } else {
                None
            };

            let mut pending_overlays = Vec::new();
            let mut offscreen_dismiss_ids = Vec::new();
            if !view.overlays.is_empty() {
                let viewport_canvas = Rect::new(
                    view.scroll_x,
                    view.scroll_y,
                    viewport_width,
                    viewport_height,
                );
                for spec in view.overlays.sorted_specs() {
                    let resolved_anchor = match &spec.anchor {
                        OverlayAnchor::Caret => caret_anchor_rect,
                        OverlayAnchor::DocPos { pos, affinity } => {
                            view.flow.caret_rect_in_visible(pos, *affinity, &visible)
                        }
                        OverlayAnchor::Selection => selection_anchor_rect,
                        OverlayAnchor::InlineObject {
                            block_id,
                            object_id,
                        } => view
                            .flow
                            .inline_object_rect_in_visible(*block_id, *object_id, &visible),
                        OverlayAnchor::Block { block_id } => {
                            view.flow.block_rect_in_visible(*block_id, &visible)
                        }
                        OverlayAnchor::TableRow { table_id, row } => view
                            .flow
                            .table_rect_in_visible(*table_id, &visible)
                            .and_then(|(table, origin)| table_row_rect(table, origin, *row)),
                        OverlayAnchor::TableColumn { table_id, col } => view
                            .flow
                            .table_rect_in_visible(*table_id, &visible)
                            .and_then(|(table, origin)| table_column_rect(table, origin, *col)),
                        OverlayAnchor::TableCell { table_id, row, col } => view
                            .flow
                            .table_rect_in_visible(*table_id, &visible)
                            .and_then(|(table, origin)| table_cell_rect(table, origin, *row, *col)),
                    };
                    match resolved_anchor {
                        Some(anchor_rect)
                            if is_anchor_visible_in_viewport(anchor_rect, viewport_canvas) =>
                        {
                            pending_overlays.push(PendingAnchoredOverlay {
                                id: spec.id,
                                z_layer: spec.z_layer,
                                anchor_rect,
                                placement: spec.placement,
                                hover_bridge: spec.dismiss.hover_bridge,
                                render: spec.render,
                            });
                        }
                        _ => {
                            if spec.dismiss.hover_bridge
                                || spec.placement.offscreen == OverlayOffscreenBehavior::Dismiss
                            {
                                offscreen_dismiss_ids.push(spec.id);
                            }
                        }
                    }
                }
                for dismissed_id in offscreen_dismiss_ids {
                    view.overlays.remove(&dismissed_id);
                }
            }

            let caret_rect = if focused
                && policy.should_show_caret()
                && view.caret_visible
                && preedit_overlay.is_none()
            {
                match &view.selection {
                    Some(DocumentSelection::Text { anchor, focus, .. }) if anchor == focus => {
                        caret_anchor_rect
                    }
                    _ => None,
                }
            } else {
                None
            };

            let active_handle = view
                .image_resize_drag
                .as_ref()
                .map(|drag| drag.corner)
                .or(view.hovered_image_handle);
            let cursor_style = if let Some(corner) = active_handle {
                match corner {
                    ImageResizeCorner::TopLeft | ImageResizeCorner::BottomRight => {
                        CursorStyle::ResizeUpRightDownLeft
                    }
                    ImageResizeCorner::TopRight | ImageResizeCorner::BottomLeft => {
                        CursorStyle::ResizeUpLeftDownRight
                    }
                }
            } else if view.table_column_drag.is_some() || view.hovered_column_divider.is_some() {
                CursorStyle::ResizeColumn
            } else if view.hovered_pointer
                || (view.hovered_link && view.can_follow_link(window.modifiers()))
            {
                CursorStyle::PointingHand
            } else if policy.can_select() || policy.editing.enabled {
                CursorStyle::IBeam
            } else {
                CursorStyle::Arrow
            };

            let placeholder = if preedit_overlay.is_none()
                && let Some(placeholder_text) =
                    view.placeholder.as_ref().filter(|text| !text.is_empty())
                && view.document.blocks.len() == 1
                && let Some(first_block) = view.document.blocks.first()
                && first_block.kind.is_paragraph()
                && first_block
                    .kind
                    .inline_content()
                    .is_some_and(|content| content.text.is_empty())
                && let Some(first_visible) = visible.first()
                && first_visible.id == first_block.id
                && !block_decorations.iter().any(|decoration| {
                    decoration.block_id == first_block.id && decoration.placeholder.is_some()
                }) {
                let first_line = first_visible
                    .layout
                    .paragraph()
                    .and_then(|paragraph| paragraph.lines.first());
                let block_font_pt = first_block
                    .style
                    .resolved_base_text(
                        &view.effective_stylesheet(),
                        &view.document.config.default_style,
                    )
                    .font_size_pt;
                let (origin_x, origin_y) = first_line
                    .map(|line| (first_visible.x + line.rect.x, first_visible.y + line.rect.y))
                    .unwrap_or((first_visible.x, first_visible.y));
                Some(PrepaintPlaceholder {
                    text: placeholder_text.clone(),
                    x: origin_x,
                    y: origin_y,
                    font_size_px: pt_to_px(block_font_pt, view.zoom).max(10.0),
                })
            } else {
                None
            };

            let focus_handle = view.focus_handle.clone();
            let smart_chip_popover_renderer: Option<SmartChipPopoverRenderer> =
                view.smart_chip_popover_renderer.clone();
            let dropdown_menu_renderer: Option<DropdownMenuRenderer> =
                view.dropdown_menu_renderer.clone();
            let (reorder_guide, file_drop_caret) = view.prepare_canvas_guides(&visible, window, cx);
            view.report_canvas_viewport(cx);

            (
                visible,
                table_paint_cells,
                accessibility_nodes,
                selection_rects,
                search_match_highlights,
                decoration_highlights,
                block_decorations,
                block_inline_decorations,
                decoration_overlays,
                image_assets,
                selected_image_overlay,
                column_divider_guide,
                reorder_guide,
                file_drop_caret,
                pending_chip_popover,
                smart_chip_popover_renderer,
                dropdown_menu_renderer,
                pending_overlays,
                pending_custom_blocks,
                pending_custom_inlines,
                placeholder,
                caret_rect,
                preedit_overlay,
                view.scroll_x,
                view.scroll_y,
                view.flow.total_height(),
                horizontal,
                view.zoom,
                view.debug_overlay,
                BlockChromeControls {
                    heading_chevrons: policy.can_collapse_headings(),
                    heading_collapse_overrides: Arc::clone(view.flow.heading_collapse_overrides()),
                    code_copy: policy.can_copy_code(),
                    code_language: policy.can_format_blocks(),
                    hovered_code_language: view.hovered_code_language,
                    copied_code_block: view.copied_code_block,
                },
                policy.editing.enabled,
                focused,
                focus_handle,
                theme,
                cursor_style,
            )
        });

        let origin_x: f32 = bounds.origin.x.into();
        let origin_y: f32 = bounds.origin.y.into();
        let rect_to_bounds = |canvas_rect: Rect| -> Bounds<Pixels> {
            Bounds::new(
                point(
                    px(origin_x + canvas_rect.x - scroll_x),
                    px(origin_y + canvas_rect.y - scroll_y),
                ),
                size(px(canvas_rect.width), px(canvas_rect.height)),
            )
        };

        let mut handled_custom_blocks = HashSet::new();
        let mut handled_custom_inlines = HashSet::new();
        let mut chrome_custom_nodes = HashMap::new();
        let mut hosted_custom_elements = Vec::new();
        let mut direct_custom_paints = Vec::new();
        let mut foreground_custom_blocks = Vec::new();
        let mut frame_diagnostics = Vec::new();

        // Prepaint Layer 1 custom chrome elements before the document hitbox so clicks inside
        // custom text, container, and grid blocks hit the document canvas for text selection and editing.
        for custom_block in pending_custom_blocks {
            if !custom_block.is_chrome {
                foreground_custom_blocks.push(custom_block);
                continue;
            }
            let node_bounds = rect_to_bounds(custom_block.canvas_rect);
            match custom_block.renderer.render(
                ErasedBlockRenderContext {
                    shape: custom_block.shape,
                    block_id: custom_block.block_id,
                    kind: &custom_block.kind,
                    data: &custom_block.data,
                    bounds: node_bounds,
                    chrome: custom_block.chrome,
                    zoom,
                    theme: &theme,
                },
                window,
                cx,
            ) {
                BlockCallbackResult::Ok(Some(output)) => {
                    handled_custom_blocks.insert(custom_block.block_id);
                    let prepainted = match output {
                        CustomRenderOutput::Element(mut element) => {
                            let available = size(
                                AvailableSpace::Definite(node_bounds.size.width),
                                AvailableSpace::Definite(node_bounds.size.height),
                            );
                            element.prepaint_as_root(node_bounds.origin, available, window, cx);
                            PrepaintedCustomChrome::Element(node_bounds, element)
                        }
                        CustomRenderOutput::DirectPaint(callback) => {
                            PrepaintedCustomChrome::DirectPaint(node_bounds, callback)
                        }
                    };
                    chrome_custom_nodes.insert(custom_block.block_id, prepainted);
                }
                BlockCallbackResult::Ok(None) => {}
                BlockCallbackResult::Invalid(detail) => {
                    frame_diagnostics.push(ExtensionDiagnostic {
                        target: ExtensionNodeTarget::Block {
                            block_id: custom_block.block_id,
                        },
                        kind: custom_block.kind,
                        detail,
                    });
                }
            }
        }

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

        // Prepaint hosted GPUI `AnyElement` leaf and inline children after the document hitbox so
        // interactive widgets receive pointer events above the document canvas.
        for custom_block in foreground_custom_blocks {
            let node_bounds = rect_to_bounds(custom_block.canvas_rect);
            match custom_block.renderer.render(
                ErasedBlockRenderContext {
                    shape: custom_block.shape,
                    block_id: custom_block.block_id,
                    kind: &custom_block.kind,
                    data: &custom_block.data,
                    bounds: node_bounds,
                    chrome: custom_block.chrome,
                    zoom,
                    theme: &theme,
                },
                window,
                cx,
            ) {
                BlockCallbackResult::Ok(Some(output)) => {
                    handled_custom_blocks.insert(custom_block.block_id);
                    match output {
                        CustomRenderOutput::Element(mut element) => {
                            let available = size(
                                AvailableSpace::Definite(node_bounds.size.width),
                                AvailableSpace::Definite(node_bounds.size.height),
                            );
                            element.prepaint_as_root(node_bounds.origin, available, window, cx);
                            hosted_custom_elements.push((node_bounds, element));
                        }
                        CustomRenderOutput::DirectPaint(callback) => {
                            direct_custom_paints.push((node_bounds, callback));
                        }
                    }
                }
                BlockCallbackResult::Ok(None) => {}
                BlockCallbackResult::Invalid(detail) => {
                    frame_diagnostics.push(ExtensionDiagnostic {
                        target: ExtensionNodeTarget::Block {
                            block_id: custom_block.block_id,
                        },
                        kind: custom_block.kind,
                        detail,
                    });
                }
            }
        }

        for custom_inline in pending_custom_inlines {
            let node_bounds = rect_to_bounds(custom_inline.canvas_rect);
            match custom_inline.renderer.render(
                ErasedInlineRenderContext {
                    block_id: custom_inline.block_id,
                    object_id: custom_inline.object_id,
                    kind: &custom_inline.kind,
                    data: &custom_inline.data,
                    bounds: node_bounds,
                    font_size_pt: custom_inline.font_size_pt,
                    text_color: custom_inline.text_color,
                    zoom,
                    theme: &theme,
                },
                window,
                cx,
            ) {
                InlineCallbackResult::Ok(Some(output)) => {
                    handled_custom_inlines
                        .insert((custom_inline.block_id, custom_inline.object_id));
                    match output {
                        CustomRenderOutput::Element(mut element) => {
                            let available = size(
                                AvailableSpace::Definite(node_bounds.size.width),
                                AvailableSpace::Definite(node_bounds.size.height),
                            );
                            element.prepaint_as_root(node_bounds.origin, available, window, cx);
                            hosted_custom_elements.push((node_bounds, element));
                        }
                        CustomRenderOutput::DirectPaint(callback) => {
                            direct_custom_paints.push((node_bounds, callback));
                        }
                    }
                }
                InlineCallbackResult::Ok(None) => {}
                InlineCallbackResult::Invalid(detail) => {
                    frame_diagnostics.push(ExtensionDiagnostic {
                        target: ExtensionNodeTarget::Inline {
                            block_id: custom_inline.block_id,
                            object_id: custom_inline.object_id,
                        },
                        kind: custom_inline.kind,
                        detail,
                    });
                }
            }
        }

        self.view.update(cx, |view, _| {
            view.extension_diagnostics = frame_diagnostics;
        });

        let window_viewport = window.viewport_size();
        let window_clamp_rect = Rect::new(
            0.0,
            0.0,
            window_viewport.width.into(),
            window_viewport.height.into(),
        );
        let viewport_clamp_rect = Rect::new(origin_x, origin_y, viewport_width, viewport_height);

        if let Some((popover, anchor_rect)) = pending_chip_popover {
            let dropdown = crate::gpui::view::components::build_dropdown_options(
                &popover,
                self.view.clone(),
                &theme,
                zoom,
                dropdown_menu_renderer.as_ref(),
                window,
                cx,
            );
            let anchor_bounds = rect_to_bounds(anchor_rect);
            let anchor_window_rect = Rect::new(
                anchor_bounds.origin.x.into(),
                anchor_bounds.origin.y.into(),
                anchor_bounds.size.width.into(),
                anchor_bounds.size.height.into(),
            );
            let placement = OverlayPlacement::below_start();

            let (inner, fixed_size) = match dropdown {
                Some((menu, _, true)) => (menu, None),
                Some((menu, count, false)) => (
                    menu,
                    Some((224.0f32, (14.0 + count as f32 * 29.0).min(240.0))),
                ),
                None => {
                    if let Some(custom_renderer) = &smart_chip_popover_renderer {
                        let context = SmartChipPopoverContext {
                            popover: &popover,
                            view: self.view.clone(),
                            theme: &theme,
                            zoom,
                        };
                        (custom_renderer(&context, window, cx), None)
                    } else {
                        let popover_w = 224.0f32;
                        let popover_h = 84.0f32;
                        (
                            build_smart_chip_popover_element(
                                &popover,
                                &theme,
                                self.view.clone(),
                                popover_w,
                                popover_h,
                            ),
                            Some((popover_w, popover_h)),
                        )
                    }
                }
            };

            let mut wrapped = div()
                .on_mouse_down(MouseButton::Left, |_, _window, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _window, cx| cx.stop_propagation())
                .on_scroll(|_, _window, cx| cx.stop_propagation())
                .child(inner)
                .into_any_element();
            let popover_size = if let Some((width, height)) = fixed_size {
                wrapped.layout_as_root(
                    size(
                        AvailableSpace::Definite(px(width)),
                        AvailableSpace::Definite(px(height)),
                    ),
                    window,
                    cx,
                );
                crate::layout::geometry::Size::new(width, height)
            } else {
                let measured = wrapped.layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                );
                crate::layout::geometry::Size::new(
                    f32::from(measured.width).max(1.0),
                    f32::from(measured.height).max(1.0),
                )
            };
            let origin = resolve_overlay_origin(
                anchor_window_rect,
                popover_size,
                window_clamp_rect,
                placement,
            );
            window.defer_draw(
                wrapped,
                point(px(origin.x), px(origin.y)),
                OverlayZLayer::Passive.deferred_priority(),
                None,
            );
        }

        let mut hover_bridges = Vec::new();
        let mut expired_hover_overlays = Vec::new();
        for overlay in pending_overlays {
            let anchor_bounds = rect_to_bounds(overlay.anchor_rect);
            let anchor_window_rect = Rect::new(
                anchor_bounds.origin.x.into(),
                anchor_bounds.origin.y.into(),
                anchor_bounds.size.width.into(),
                anchor_bounds.size.height.into(),
            );
            let inner = (overlay.render)(
                &OverlayRenderContext {
                    id: &overlay.id,
                    view: self.view.clone(),
                    anchor_bounds,
                    viewport_bounds: bounds,
                    theme: &theme,
                    zoom,
                },
                window,
                cx,
            );
            let mut wrapped = div()
                .on_mouse_down(MouseButton::Left, |_, _window, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _window, cx| cx.stop_propagation())
                .on_scroll(|_, _window, cx| cx.stop_propagation())
                .child(inner)
                .into_any_element();
            let measured = wrapped.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let overlay_size = crate::layout::geometry::Size::new(
                f32::from(measured.width).max(1.0),
                f32::from(measured.height).max(1.0),
            );
            let (clamp_rect, content_mask) = if overlay.placement.clamp_to_window {
                (window_clamp_rect, None)
            } else {
                (viewport_clamp_rect, Some(ContentMask { bounds }))
            };
            let origin = resolve_overlay_origin(
                anchor_window_rect,
                overlay_size,
                clamp_rect,
                overlay.placement,
            );
            if overlay.hover_bridge {
                let popup = Rect::new(origin.x, origin.y, overlay_size.width, overlay_size.height);
                let mouse = window.mouse_position();
                let pointer = crate::layout::geometry::Point::new(mouse.x.into(), mouse.y.into());
                if !is_pointer_in_hover_bridge(anchor_window_rect, popup, pointer)
                    && !self.view.read(cx).canvas_drag_allowed()
                {
                    expired_hover_overlays.push(overlay.id);
                    continue;
                }
                hover_bridges.push((overlay.id, anchor_window_rect, popup));
            }
            window.defer_draw(
                wrapped,
                point(px(origin.x), px(origin.y)),
                overlay.z_layer.deferred_priority(),
                content_mask,
            );
        }
        if !expired_hover_overlays.is_empty() {
            self.view.update(cx, |view, _| {
                for id in &expired_hover_overlays {
                    view.overlays.remove(id);
                }
            });
        }

        RichPrepaintState {
            visible_blocks,
            table_paint_cells,
            accessibility_nodes,
            selection_rects,
            search_match_highlights,
            decoration_highlights,
            block_decorations,
            block_inline_decorations,
            decoration_overlays,
            image_assets,
            selected_image_overlay,
            column_divider_guide,
            reorder_guide,
            file_drop_caret,
            handled_custom_blocks,
            handled_custom_inlines,
            chrome_custom_nodes,
            hosted_custom_elements,
            direct_custom_paints,
            placeholder,
            caret_rect,
            preedit_overlay,
            scroll_x,
            scroll_y,
            total_height,
            horizontal,
            zoom,
            debug_overlay,
            chrome_controls,
            hover_bridges,
            editable,
            focused,
            focus_handle,
            theme,
            cursor_style,
            hitbox,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(prepaint.cursor_style, &prepaint.hitbox);
        if prepaint.editable {
            window.handle_input(
                &prepaint.focus_handle,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
            if prepaint.focused {
                let anchor_key = prepaint.caret_rect.map(|rect| {
                    (
                        rect.x.round() as i32,
                        rect.y.round() as i32,
                        prepaint.scroll_x.round() as i32,
                        prepaint.scroll_y.round() as i32,
                    )
                });
                let moved = self.view.update(cx, |view, _| {
                    view.last_ime_anchor.replace(anchor_key) != Some(anchor_key)
                });
                if moved {
                    window.invalidate_character_coordinates();
                }
            }
        }
        if !prepaint.hover_bridges.is_empty() {
            let bridges = std::mem::take(&mut prepaint.hover_bridges);
            let view = self.view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != gpui_kit::DispatchPhase::Capture || event.dragging() {
                    return;
                }
                let pointer = crate::layout::geometry::Point::new(
                    f32::from(event.position.x),
                    f32::from(event.position.y),
                );
                view.update(cx, |view, cx| {
                    let mut changed = false;
                    for (id, anchor, popup) in &bridges {
                        if !is_pointer_in_hover_bridge(*anchor, *popup, pointer) {
                            changed |= view.overlays.remove(id);
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                });
            });
        }
        RichDocumentView::register_canvas_pointer_handlers(&self.view, prepaint.hitbox.id, window);

        let origin_x: f32 = bounds.origin.x.into();
        let origin_y: f32 = bounds.origin.y.into();
        let viewport_width: f32 = bounds.size.width.into();
        let viewport_height: f32 = bounds.size.height.into();
        let canvas_to_window = |canvas_x: f32, canvas_y: f32| -> Point<Pixels> {
            point(
                px(origin_x + canvas_x - prepaint.scroll_x),
                px(origin_y + canvas_y - prepaint.scroll_y),
            )
        };

        let theme = &prepaint.theme;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Layer 0: Fluid canvas backdrop or desk + infinite-length continuous paper sheet.
            if let Some(sheet) = prepaint.horizontal.paper_sheet {
                if theme.canvas.desk_background.a > 0.0 {
                    window.paint_quad(fill(bounds, theme.canvas.desk_background));
                }

                let sheet_height = sheet.resolve_height(prepaint.total_height, viewport_height);
                let sheet_origin = canvas_to_window(sheet.x, sheet.top_y);
                let sheet_bounds =
                    Bounds::new(sheet_origin, size(px(sheet.width), px(sheet_height)));
                let sheet_radius = Corners::all(px(theme.paper.radius.max(0.0)));
                if !theme.paper.shadow.is_empty() {
                    window.paint_drop_shadows(sheet_bounds, sheet_radius, &theme.paper.shadow);
                }
                let border_width = theme.paper.border_width.max(0.0);
                let border_color = if border_width > 0.0 {
                    theme.paper.border
                } else {
                    gpui_kit::transparent_black()
                };
                if theme.canvas.surface_background.a > 0.0 || border_width > 0.0 {
                    window.paint_quad(quad(
                        sheet_bounds,
                        sheet_radius,
                        theme.canvas.surface_background,
                        Edges::all(px(border_width)),
                        border_color,
                        BorderStyle::Solid,
                    ));
                }
            } else if theme.canvas.surface_background.a > 0.0 {
                window.paint_quad(fill(bounds, theme.canvas.surface_background));
            }

            // Layer 1: Block chrome (tables, blockquotes, code frames, rules, list markers, chevrons, custom chrome).
            for visible in &prepaint.visible_blocks {
                paint_block_chrome(
                    &visible.layout,
                    visible.x,
                    visible.y,
                    prepaint.zoom,
                    &prepaint.chrome_controls,
                    bounds,
                    &mut prepaint.chrome_custom_nodes,
                    &prepaint.table_paint_cells,
                    theme,
                    &canvas_to_window,
                    window,
                    cx,
                );
            }

            // Layer 2: Ephemeral decoration highlights (find/comments) and active selection highlights.
            for decoration in &prepaint.block_decorations {
                let rect = decoration.rect;
                let bounds = Bounds::new(
                    canvas_to_window(rect.x, rect.y),
                    size(px(rect.width), px(rect.height)),
                );
                if let Some(color) = decoration.highlight {
                    window.paint_quad(fill(bounds, theme.resolve_inline_background(color, false)));
                }
                if let Some(color) = decoration.outline {
                    window.paint_quad(outline(bounds, rgba_to_hsla(color), BorderStyle::Solid));
                }
            }
            for (rect, is_active) in &prepaint.search_match_highlights {
                let top_left = canvas_to_window(rect.x, rect.y);
                let highlight_color = if *is_active {
                    theme.canvas.search_active_match_background
                } else {
                    theme.canvas.search_match_background
                };
                window.paint_quad(fill(
                    Bounds::new(top_left, size(px(rect.width), px(rect.height))),
                    highlight_color,
                ));
            }
            for (rect, color) in &prepaint.decoration_highlights {
                let top_left = canvas_to_window(rect.x, rect.y);
                window.paint_quad(fill(
                    Bounds::new(top_left, size(px(rect.width), px(rect.height))),
                    theme.resolve_inline_background(*color, false),
                ));
            }
            for rect in &prepaint.selection_rects {
                let top_left = canvas_to_window(rect.x, rect.y);
                window.paint_quad(fill(
                    Bounds::new(top_left, size(px(rect.width), px(rect.height))),
                    theme.canvas.selection_background,
                ));
            }

            // Layer 3: Inline backgrounds (highlight colors and inline code pills).
            for visible in &prepaint.visible_blocks {
                paint_block_inline_backgrounds(
                    &visible.layout,
                    visible.x,
                    visible.y,
                    prepaint.zoom,
                    &prepaint.table_paint_cells,
                    theme,
                    &canvas_to_window,
                    window,
                );
            }

            // Layer 4: Foreground glyphs, decorations, inline objects, and custom node extensions.
            for visible in &prepaint.visible_blocks {
                paint_block_foreground(
                    &visible.layout,
                    visible.x,
                    visible.y,
                    prepaint.zoom,
                    prepaint.debug_overlay,
                    theme,
                    &prepaint.block_inline_decorations,
                    &prepaint.image_assets,
                    &prepaint.handled_custom_blocks,
                    &prepaint.handled_custom_inlines,
                    &prepaint.table_paint_cells,
                    &canvas_to_window,
                    window,
                    cx,
                );
            }
            for (node_bounds, paint_callback) in prepaint.direct_custom_paints.drain(..) {
                paint_callback(node_bounds, theme, window, cx);
            }
            for (node_bounds, mut element) in prepaint.hosted_custom_elements.drain(..) {
                let clipped_mask = bounds.intersect(&node_bounds);
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: clipped_mask,
                    }),
                    |window| {
                        element.paint(window, cx);
                    },
                );
            }
            for decoration in &prepaint.block_decorations {
                if let Some(placeholder) = &decoration.placeholder {
                    paint_small_label(
                        &placeholder.text,
                        canvas_to_window(placeholder.x, placeholder.y),
                        placeholder.font_size_px,
                        theme.canvas.muted_text,
                        &theme.ui.font_family,
                        window,
                        cx,
                    );
                }
                if let Some((rect, label)) = &decoration.gutter {
                    let origin = canvas_to_window(rect.x, rect.y);
                    let bounds = window
                        .content_mask()
                        .bounds
                        .intersect(&Bounds::new(origin, size(px(rect.width), px(rect.height))));
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        paint_small_label(
                            label,
                            origin,
                            rect.height / 1.25,
                            theme.canvas.muted_text,
                            &theme.ui.font_family,
                            window,
                            cx,
                        );
                    });
                }
            }
            if let Some(placeholder) = &prepaint.placeholder {
                let origin = canvas_to_window(placeholder.x, placeholder.y);
                paint_small_label(
                    placeholder.text.as_ref(),
                    origin,
                    placeholder.font_size_px,
                    theme.canvas.muted_text,
                    &theme.ui.font_family,
                    window,
                    cx,
                );
            }

            // Layer 5: Ephemeral decoration overlays (ghost text, remote carets), image handles,
            // table column resize guide, active caret/IME preedit, smart chip popovers, and scrollbars.
            for overlay in &prepaint.decoration_overlays {
                paint_decoration_overlay(
                    overlay,
                    prepaint.zoom,
                    theme,
                    &canvas_to_window,
                    window,
                    cx,
                );
            }
            if let Some(guide) = &prepaint.column_divider_guide {
                let guide_w = if guide.dragging { 2.5 } else { 2.0 };
                let guide_color = if guide.dragging {
                    theme.canvas.accent
                } else {
                    theme.canvas.accent.alpha(0.65)
                };
                let guide_origin = canvas_to_window(guide.canvas_x - guide_w * 0.5, guide.table_y);
                window.paint_quad(fill(
                    Bounds::new(guide_origin, size(px(guide_w), px(guide.table_height))),
                    guide_color,
                ));
            }
            if let Some(guide) = prepaint.reorder_guide {
                window.paint_quad(fill(
                    Bounds::new(
                        canvas_to_window(guide.x, guide.y),
                        size(px(guide.width), px(guide.height)),
                    ),
                    theme.ui.focus_ring,
                ));
            }
            if let Some(caret) = prepaint.file_drop_caret {
                window.paint_quad(fill(
                    Bounds::new(
                        canvas_to_window(caret.x.round(), caret.y.round()),
                        size(px(theme.canvas.caret_width.max(1.0)), px(caret.height)),
                    ),
                    theme.canvas.caret_color,
                ));
            }
            if let Some(selected_img) = &prepaint.selected_image_overlay {
                paint_selected_image_handles(selected_img, theme, &canvas_to_window, window, cx);
            }
            if let Some(preedit_overlay) = &prepaint.preedit_overlay {
                paint_ime_preedit(preedit_overlay, theme, &canvas_to_window, window, cx);
            } else if let Some(caret) = prepaint.caret_rect {
                let top_left = canvas_to_window(caret.x.round(), caret.y.round());
                let caret_width = theme.canvas.caret_width.max(1.0);
                let caret_radius = theme.canvas.caret_radius.max(0.0);
                let caret_bounds =
                    Bounds::new(top_left, size(px(caret_width), px(caret.height.max(12.0))));
                if caret_radius > 0.0 {
                    window.paint_quad(quad(
                        caret_bounds,
                        Corners::all(px(caret_radius)),
                        theme.canvas.caret_color,
                        Edges::all(px(0.0)),
                        gpui_kit::transparent_black(),
                        BorderStyle::Solid,
                    ));
                } else {
                    window.paint_quad(fill(caret_bounds, theme.canvas.caret_color));
                }
            }

            if theme.scrollbar.visibility != ScrollbarVisibility::Hidden {
                let show_vertical = theme.scrollbar.visibility == ScrollbarVisibility::Always
                    || prepaint.total_height > viewport_height + 1.0;
                let show_horizontal = theme.scrollbar.visibility == ScrollbarVisibility::Always
                    || prepaint.horizontal.canvas_width > viewport_width + 1.0;
                let track_padding = 4.0;
                let thumb_thickness = theme.scrollbar.width.max(2.0);
                let thumb_radius = theme.scrollbar.radius.max(0.0);

                if show_vertical {
                    let track_height = (viewport_height - 2.0 * track_padding).max(20.0);
                    let track_x = origin_x + viewport_width - thumb_thickness - track_padding;
                    if let Some(track_color) = theme.scrollbar.track {
                        let track_bounds = Bounds::new(
                            point(px(track_x), px(origin_y + track_padding)),
                            size(px(thumb_thickness), px(track_height)),
                        );
                        window.paint_quad(quad(
                            track_bounds,
                            Corners::all(px(thumb_radius)),
                            track_color,
                            Edges::all(px(0.0)),
                            gpui_kit::transparent_black(),
                            BorderStyle::Solid,
                        ));
                    }
                    let visible_ratio = if prepaint.total_height > 0.0 {
                        (viewport_height / prepaint.total_height).clamp(0.05, 1.0)
                    } else {
                        1.0
                    };
                    let thumb_height = (track_height * visible_ratio)
                        .clamp(28.0_f32.min(track_height), track_height);
                    let max_scroll = (prepaint.total_height - viewport_height).max(1.0);
                    let progress = (prepaint.scroll_y / max_scroll).clamp(0.0, 1.0);
                    let thumb_y =
                        origin_y + track_padding + progress * (track_height - thumb_height);
                    let thumb_bounds = Bounds::new(
                        point(px(track_x), px(thumb_y)),
                        size(px(thumb_thickness), px(thumb_height)),
                    );
                    window.paint_quad(quad(
                        thumb_bounds,
                        Corners::all(px(thumb_radius)),
                        theme.scrollbar.thumb,
                        Edges::all(px(0.0)),
                        gpui_kit::transparent_black(),
                        BorderStyle::Solid,
                    ));
                }

                if show_horizontal {
                    let track_width = (viewport_width - 2.0 * track_padding - 12.0).max(20.0);
                    let track_y = origin_y + viewport_height - thumb_thickness - track_padding;
                    if let Some(track_color) = theme.scrollbar.track {
                        let track_bounds = Bounds::new(
                            point(px(origin_x + track_padding), px(track_y)),
                            size(px(track_width), px(thumb_thickness)),
                        );
                        window.paint_quad(quad(
                            track_bounds,
                            Corners::all(px(thumb_radius)),
                            track_color,
                            Edges::all(px(0.0)),
                            gpui_kit::transparent_black(),
                            BorderStyle::Solid,
                        ));
                    }
                    let visible_ratio = if prepaint.horizontal.canvas_width > 0.0 {
                        (viewport_width / prepaint.horizontal.canvas_width).clamp(0.05, 1.0)
                    } else {
                        1.0
                    };
                    let thumb_width =
                        (track_width * visible_ratio).clamp(28.0_f32.min(track_width), track_width);
                    let max_scroll_x = (prepaint.horizontal.canvas_width - viewport_width).max(1.0);
                    let progress = (prepaint.scroll_x / max_scroll_x).clamp(0.0, 1.0);
                    let thumb_x = origin_x + track_padding + progress * (track_width - thumb_width);
                    let thumb_bounds = Bounds::new(
                        point(px(thumb_x), px(track_y)),
                        size(px(thumb_width), px(thumb_thickness)),
                    );
                    window.paint_quad(quad(
                        thumb_bounds,
                        Corners::all(px(thumb_radius)),
                        theme.scrollbar.thumb,
                        Edges::all(px(0.0)),
                        gpui_kit::transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::block::PlacedChildBlock;

    #[test]
    fn table_paint_retains_intersecting_rowspans_and_overflow_in_cell_order() {
        let cell = |id, row, rowspan, height, children| TableCellLayout {
            cell_id: BlockId(id),
            row,
            col: 0,
            cell_index: 0,
            colspan: 1,
            rowspan,
            is_header: false,
            rect: Rect::new(0.0, row as f32 * 40.0, 40.0, height),
            background: None,
            children,
        };
        let overflow = Arc::new(BlockLayout {
            id: BlockId(9),
            version: 0,
            width: 40.0,
            height: 12.0,
            space_before_px: 0.0,
            space_after_px: 0.0,
            kind: BlockLayoutKind::HorizontalRule { rule_y: 6.0 },
        });
        let layout = Arc::new(BlockLayout {
            id: BlockId(1),
            version: 0,
            width: 40.0,
            height: 480.0,
            space_before_px: 0.0,
            space_after_px: 0.0,
            kind: BlockLayoutKind::Table(TableLayout {
                total_width: 40.0,
                total_height: 480.0,
                border_style: Default::default(),
                column_widths: vec![40.0],
                row_heights: vec![40.0; 12],
                cells: vec![
                    cell(2, 0, 4, 160.0, vec![]),
                    cell(3, 0, 1, 40.0, vec![]),
                    cell(4, 1, 1, 40.0, vec![]),
                    cell(5, 2, 1, 40.0, vec![]),
                    cell(6, 3, 1, 40.0, vec![]),
                    cell(
                        7,
                        11,
                        1,
                        40.0,
                        vec![PlacedChildBlock {
                            x: 0.0,
                            y: -355.0,
                            layout: overflow,
                        }],
                    ),
                ],
            }),
        });
        let table = layout.table_layout().unwrap();
        let index = TablePaintIndex::new(&layout, table);
        let mut visible = Vec::new();
        index.collect(1, 85.0, 100.0, &mut visible);
        assert_eq!(visible, [0, 3, 5]);
    }
}
