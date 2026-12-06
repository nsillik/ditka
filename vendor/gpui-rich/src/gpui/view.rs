//! Interactive GPUI view hosting [`RichDocumentElement`] with command-driven actions,
//! policy gating, theming, host events, keyboard navigation, IME input, and core editing.

use crate::gpui::asset::{AssetProvider, LoadedAsset, decode_bundled_image, decode_image_asset};
use crate::gpui::completion::{CompletionManager, CompletionMenuConfig, CompletionMenuRenderer};
use crate::gpui::element::{RichDocumentElement, TablePaintCache};
use crate::gpui::extension::{
    BlockRenderer, CommandExecutionResult, EditCommandContext, ExtensionDiagnostic,
    ExtensionPlugin, ExtensionRegistrationError, ExtensionRegistry, InlineRenderer, QueryContext,
    ReadCommandContext, ReadCommandOutcome,
};
use crate::gpui::overlay::{
    OverlayId, OverlayKeyAction, OverlayKeyResult, OverlayRegistry, OverlaySpec,
};
use crate::gpui::shaper::{FontResolver, GpuiGlyphBackend, GpuiShaper};
use crate::gpui::theme::RichTheme;
use crate::layout::block::BlockChromeMetrics;
use crate::layout::flow::{FlowLayout, TableColumnDividerHit, resolve_horizontal_metrics};
use crate::layout::geometry::{Point, Rect, pt_to_px};
use crate::layout::shaper::ShaperRunSpec;
use crate::model::block::{
    BlockId, BlockKind, BlockNode, BlockSpec, ColumnSpec, Document, ListKind, NumberStyle,
};
use crate::model::clipboard::{ClipboardBlock, ClipboardFragment};
use crate::model::codec::{CodecError, DynamicDocumentCodec};
use crate::model::command::{
    CommandDecision, CommandEffectKind, CommandMiddleware, CommandOutcome, CommandResolution,
    CommandSource, Edit, ExtensionCommand, ExtensionInvocation, InteractionPolicy, MarkKind,
    MiddlewareContext, MoveDirection, MoveUnit, ReadOnly, ResolvedCommand, RichCommand,
};
use crate::model::decoration::DecorationProvider;
use crate::model::inline::{
    ChipKind, ImageAssetId, ImageAssetSource, InlineContent, InlineObject, InlineObjectId,
    InlineSpec, OBJECT_REPLACEMENT_UTF8_LEN,
};
use crate::model::selection::{Affinity, DocPos, DocumentSelection, PathSegment};
use crate::model::style::{
    BlockStyle, Edges, HorizontalLayout, InlineStyle, LinkTarget, NamedStyle, RgbaColor, StyleId,
    StyleSheet, TextAlign,
};
use crate::model::sync::{CrdtSyncBridge, SyncDelta};
use crate::model::transaction::{
    BoundaryDeleteOutcome, ChangeSet, History, HistoryMergeGroup, Step, Transaction,
};
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Element, ElementId, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point as GpuiPoint,
    Refineable, Render, ScrollDelta, ScrollEvent, StyleRefinement, Styled, Task, UTF16Selection,
    Window, actions, div, point, px, size,
};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

mod actions;
mod anchors;
mod canvas_drag;
mod clipboard;
mod commands;
pub(crate) mod components;
mod input;
mod navigation;
mod queries;
mod source;
mod structure;
mod table;

pub use crate::model::query::ActiveTableContext;
pub use actions::*;
pub use canvas_drag::CanvasDragSource;
pub use components::{DropdownMenuRenderer, DropdownMenuSnapshot};
pub(crate) use input::image_resize_handle_rects;
use input::{
    extract_clipboard_fragment, extract_clipboard_html, is_external_uri, last_text_pos_in_nodes,
    next_grapheme_boundary, next_word_boundary, previous_grapheme_boundary, previous_word_boundary,
    table_cell_of,
};
pub use queries::*;
pub(crate) use structure::is_escaped;
pub use structure::{InputRule, InputRuleContext, InputRuleFeature, InputRuleMatch};

const CARET_BLINK_PAUSE_DELAY: Duration = Duration::from_millis(500);
const CARET_SCROLL_MARGIN_PX: f32 = 28.0;
const MAX_LIST_INDENT_LEVEL: u8 = 6;
const CLIPBOARD_HTML_METADATA_KEY: &str = "gpui_rich_html";
const CLIPBOARD_FRAGMENT_METADATA_KEY: &str = "gpui_rich_fragment_v1";

/// Theme resolution policy used when a view is initialized or configured.
#[derive(Clone)]
#[non_exhaustive]
pub enum ThemeSource {
    Explicit(Box<RichTheme>),
    FollowApp,
}

/// Initial host-facing configuration for a rich document view.
#[derive(Clone)]
#[non_exhaustive]
pub struct ViewConfig {
    pub policy: InteractionPolicy,
    pub theme: ThemeSource,
    pub style_override: Option<StyleSheet>,
    pub chrome_metrics: BlockChromeMetrics,
    pub completion: CompletionMenuConfig,
    pub completion_renderer: Option<CompletionMenuRenderer>,
    pub emit_hover_events: bool,
    pub open_external_links: bool,
}

impl Default for ViewConfig {
    fn default() -> Self {
        Self {
            policy: InteractionPolicy::viewer(),
            theme: ThemeSource::Explicit(Box::default()),
            style_override: None,
            chrome_metrics: BlockChromeMetrics::default(),
            completion: CompletionMenuConfig::default(),
            completion_renderer: None,
            emit_hover_events: false,
            open_external_links: true,
        }
    }
}

impl ViewConfig {
    /// Sets the interaction policy governing user commands.
    pub fn with_policy(mut self, policy: InteractionPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Sets the theme resolution source.
    pub fn with_theme(mut self, theme: ThemeSource) -> Self {
        self.theme = theme;
        self
    }

    /// Sets a view-only stylesheet overlay merged during layout.
    pub fn with_style_override(mut self, style_override: Option<StyleSheet>) -> Self {
        self.style_override = style_override;
        self
    }

    /// Sets view-only block chrome geometry metrics.
    pub fn with_chrome_metrics(mut self, chrome_metrics: BlockChromeMetrics) -> Self {
        self.chrome_metrics = chrome_metrics;
        self
    }

    /// Sets completion menu sizing configuration.
    pub fn with_completion(mut self, completion: CompletionMenuConfig) -> Self {
        self.completion = completion;
        self
    }

    /// Sets an optional custom completion menu renderer.
    pub fn with_completion_renderer(
        mut self,
        completion_renderer: Option<CompletionMenuRenderer>,
    ) -> Self {
        self.completion_renderer = completion_renderer;
        self
    }

    /// Enables or disables structured pointer hover events.
    pub fn with_emit_hover_events(mut self, emit_hover_events: bool) -> Self {
        self.emit_hover_events = emit_hover_events;
        self
    }

    /// Controls whether external links open automatically on click.
    pub fn with_open_external_links(mut self, open_external_links: bool) -> Self {
        self.open_external_links = open_external_links;
        self
    }
}

/// A field operation in a [`ViewConfigPatch`].
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ConfigChange<T> {
    #[default]
    Keep,
    Set(T),
    Clear,
}

impl<T> ConfigChange<T> {
    fn resolve(self, default: impl FnOnce() -> T) -> Option<T> {
        match self {
            Self::Keep => None,
            Self::Set(value) => Some(value),
            Self::Clear => Some(default()),
        }
    }

    fn optional(self) -> Option<Option<T>> {
        match self {
            Self::Keep => None,
            Self::Set(value) => Some(Some(value)),
            Self::Clear => Some(None),
        }
    }
}

/// Partial update to host-facing view configuration. `Clear` restores that setting's default.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ViewConfigPatch {
    pub policy: ConfigChange<InteractionPolicy>,
    pub theme: ConfigChange<ThemeSource>,
    pub style_override: ConfigChange<StyleSheet>,
    pub chrome_metrics: ConfigChange<BlockChromeMetrics>,
    pub completion: ConfigChange<CompletionMenuConfig>,
    pub completion_renderer: ConfigChange<CompletionMenuRenderer>,
    pub emit_hover_events: ConfigChange<bool>,
    pub open_external_links: ConfigChange<bool>,
}

impl ViewConfigPatch {
    /// Creates an empty configuration patch that leaves all settings unchanged.
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates the interaction policy.
    pub fn with_policy(mut self, change: ConfigChange<InteractionPolicy>) -> Self {
        self.policy = change;
        self
    }

    /// Updates the theme resolution source.
    pub fn with_theme(mut self, change: ConfigChange<ThemeSource>) -> Self {
        self.theme = change;
        self
    }

    /// Updates the view-only stylesheet overlay.
    pub fn with_style_override(mut self, change: ConfigChange<StyleSheet>) -> Self {
        self.style_override = change;
        self
    }

    /// Updates block chrome metrics.
    pub fn with_chrome_metrics(mut self, change: ConfigChange<BlockChromeMetrics>) -> Self {
        self.chrome_metrics = change;
        self
    }

    /// Updates completion menu sizing.
    pub fn with_completion(mut self, change: ConfigChange<CompletionMenuConfig>) -> Self {
        self.completion = change;
        self
    }

    /// Updates the custom completion menu renderer.
    pub fn with_completion_renderer(
        mut self,
        change: ConfigChange<CompletionMenuRenderer>,
    ) -> Self {
        self.completion_renderer = change;
        self
    }

    /// Updates whether hover events are emitted.
    pub fn with_emit_hover_events(mut self, change: ConfigChange<bool>) -> Self {
        self.emit_hover_events = change;
        self
    }

    /// Updates whether external links open automatically.
    pub fn with_open_external_links(mut self, change: ConfigChange<bool>) -> Self {
        self.open_external_links = change;
        self
    }
}

/// Result of applying a configuration patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConfigOutcome {
    Unchanged,
    Changed,
}

/// Optional host callback applied on top of the resolved [`RichTheme`] (including live
/// `gpui-kit` theme updates when [`ThemeSource::FollowApp`] is configured).
pub type ThemeCustomizer = Rc<dyn Fn(&mut RichTheme, &App)>;

/// Context passed to a custom [`SmartChipPopoverRenderer`].
pub struct SmartChipPopoverContext<'render> {
    pub(crate) popover: &'render ActiveSmartChipPopover,
    pub(crate) view: Entity<RichDocumentView>,
    pub(crate) theme: &'render RichTheme,
    pub(crate) zoom: f32,
}

impl<'render> SmartChipPopoverContext<'render> {
    /// Borrows the active smart-chip popover metadata.
    pub const fn popover(&self) -> &'render ActiveSmartChipPopover {
        self.popover
    }

    /// Borrows the owning [`RichDocumentView`] entity handle.
    pub const fn view(&self) -> &Entity<RichDocumentView> {
        &self.view
    }

    /// Borrows the active [`RichTheme`].
    pub const fn theme(&self) -> &'render RichTheme {
        self.theme
    }

    /// Returns the current document zoom factor.
    pub const fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Copies the chip label to the system clipboard and dismisses the popover.
    pub fn copy_label_and_dismiss(&self, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.popover.label.clone()));
        self.dismiss(cx);
    }

    /// Dismisses the active smart chip popover.
    pub fn dismiss(&self, cx: &mut App) {
        self.view.update(cx, |this, cx| {
            this.dismiss_chip_popover(cx);
        });
    }
}

/// Optional host callback replacing the default smart chip popover UI.
pub type SmartChipPopoverRenderer =
    Rc<dyn Fn(&SmartChipPopoverContext<'_>, &mut Window, &mut App) -> AnyElement>;

/// Interactive viewer and rich text editor host for a non-paginated document.
pub struct RichDocumentView {
    pub(crate) document: Document,
    source: Option<Box<source::SourceView>>,
    pub(crate) history: History,
    pub(crate) flow: FlowLayout<GpuiGlyphBackend>,
    pub(super) table_paint_cache: TablePaintCache,
    pub(crate) selection: Option<DocumentSelection>,
    pub focus_handle: FocusHandle,
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) zoom: f32,
    pub(crate) debug_overlay: bool,
    policy: InteractionPolicy,
    theme: RichTheme,
    follow_app_theme: bool,
    theme_customizer: Option<ThemeCustomizer>,
    pub(crate) last_ui_font_family: gpui_kit::SharedString,
    pub(crate) placeholder: Option<gpui_kit::SharedString>,
    pub(crate) smart_chip_popover_renderer: Option<SmartChipPopoverRenderer>,
    pub(crate) dropdown_menu_renderer: Option<DropdownMenuRenderer>,
    pub open_external_links: bool,
    pub ime_preedit: Option<ImePreedit>,
    pub(crate) extensions: ExtensionRegistry,
    pub(crate) extension_diagnostics: Vec<ExtensionDiagnostic>,
    pub(crate) navigation: navigation::NavigationState,
    pub(crate) pending_reveal: Option<DocPos>,
    input_rules: Vec<Box<dyn InputRule>>,
    pending_input_rule_undo: Option<structure::InputRuleUndo>,
    pub(crate) font_resolver: Option<Box<FontResolver>>,
    pub(crate) decoration_providers: Vec<(DecorationProviderId, Box<dyn DecorationProvider>)>,
    pub(crate) last_viewport_bounds: Bounds<Pixels>,
    pub(crate) hover_target: Option<HoverTarget>,
    emit_hover_events: bool,
    canvas_hover_position: Option<GpuiPoint<Pixels>>,
    last_reported_viewport: (f32, f32, f32),
    canvas_drag: Option<canvas_drag::CanvasDrag>,
    pub(crate) hovered_link: bool,
    pub(crate) hovered_code_language: Option<BlockId>,
    canvas_drag_scroll_pending: bool,
    external_drag_position: Option<GpuiPoint<Pixels>>,
    pub(crate) hovered_pointer: bool,
    pub(crate) caret_visible: bool,
    pub(crate) last_ime_anchor: Option<Option<(i32, i32, i32, i32)>>,
    pub(crate) copied_code_block: Option<BlockId>,
    pub(crate) selected_image: Option<SelectedInlineImage>,
    pub(crate) image_resize_drag: Option<ImageResizeDrag>,
    pub(crate) hovered_image_handle: Option<ImageResizeCorner>,
    pub(crate) active_chip_popover: Option<ActiveSmartChipPopover>,
    pub(crate) overlays: OverlayRegistry,
    pub(crate) completion: CompletionManager,
    pub(crate) hovered_column_divider: Option<TableColumnDividerHit>,
    pub(crate) table_column_drag: Option<TableColumnDrag>,
    asset_provider: Option<Arc<dyn AssetProvider>>,
    asset_cache: HashMap<ImageAssetId, LoadedAsset>,
    asset_tasks: HashMap<ImageAssetId, Task<()>>,
    _copy_feedback_task: Task<()>,
    _paste_task: Task<()>,
    document_revision: u64,
    was_focused: bool,
    blink_epoch: usize,
    _blink_task: Task<()>,
    middleware: Vec<(MiddlewareId, Box<dyn CommandMiddleware>)>,
    next_middleware_id: u64,
    next_decoration_provider_id: u64,
    dragging: bool,
    drag_moved: bool,
    drag_origin: Option<Point>,
    drag_anchor_pos: Option<DocPos>,
    pending_link: Option<String>,
    pending_chip: Option<(BlockId, InlineObjectId)>,
    pending_footnote: Option<crate::model::anchors::AnchorId>,
}

impl EventEmitter<RichDocumentEvent> for RichDocumentView {}

impl RichDocumentView {
    /// Creates a new interactive viewer wrapping `document` with [`InteractionPolicy::viewer`]
    /// and [`RichTheme::light`].
    pub fn new(document: Document, cx: &mut Context<Self>) -> Self {
        Self::new_with_config(document, ViewConfig::default(), cx)
    }

    /// Creates a view with host configuration applied before it is first rendered.
    pub fn new_with_config(document: Document, config: ViewConfig, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            document,
            source: None,
            history: History::default(),
            flow: FlowLayout::default(),
            table_paint_cache: TablePaintCache::default(),
            selection: None,
            focus_handle: cx.focus_handle(),
            scroll_x: 0.0,
            scroll_y: 0.0,
            zoom: 1.0,
            debug_overlay: false,
            policy: InteractionPolicy::viewer(),
            theme: RichTheme::light(),
            follow_app_theme: false,
            theme_customizer: None,
            last_ui_font_family: RichTheme::light().ui.font_family,
            placeholder: None,
            smart_chip_popover_renderer: None,
            dropdown_menu_renderer: None,
            open_external_links: true,
            ime_preedit: None,
            extensions: ExtensionRegistry::new(),
            extension_diagnostics: Vec::new(),
            navigation: navigation::NavigationState::default(),
            pending_reveal: None,
            input_rules: Vec::new(),
            pending_input_rule_undo: None,
            font_resolver: None,
            decoration_providers: Vec::new(),
            last_viewport_bounds: Bounds::default(),
            hover_target: None,
            emit_hover_events: false,
            canvas_hover_position: None,
            last_reported_viewport: (0.0, 0.0, 1.0),
            canvas_drag: None,
            canvas_drag_scroll_pending: false,
            external_drag_position: None,
            hovered_link: false,
            hovered_code_language: None,
            hovered_pointer: false,
            caret_visible: true,
            last_ime_anchor: None,
            copied_code_block: None,
            selected_image: None,
            image_resize_drag: None,
            hovered_image_handle: None,
            active_chip_popover: None,
            overlays: OverlayRegistry::default(),
            completion: CompletionManager::default(),
            hovered_column_divider: None,
            table_column_drag: None,
            asset_provider: None,
            asset_cache: HashMap::new(),
            asset_tasks: HashMap::new(),
            _copy_feedback_task: Task::ready(()),
            _paste_task: Task::ready(()),
            document_revision: 0,
            was_focused: false,
            blink_epoch: 0,
            _blink_task: Task::ready(()),
            middleware: Vec::new(),
            next_middleware_id: 1,
            next_decoration_provider_id: 1,
            dragging: false,
            drag_moved: false,
            drag_origin: None,
            drag_anchor_pos: None,
            pending_link: None,
            pending_chip: None,
            pending_footnote: None,
        };
        view.policy = config.policy;
        view.open_external_links = config.open_external_links;
        view.flow.configure_presentation(
            Some(config.style_override),
            Some(config.chrome_metrics),
            false,
        );
        match config.theme {
            ThemeSource::Explicit(theme) => {
                view.last_ui_font_family = theme.ui.font_family.clone();
                view.theme = *theme;
            }
            ThemeSource::FollowApp => view.follow_app_theme = true,
        }
        view.configure_completion_menu(
            Some(config.completion),
            Some(config.completion_renderer),
            cx,
        );
        view.emit_hover_events = config.emit_hover_events;
        view
    }

    /// Applies a partial host configuration. `Clear` restores the corresponding default.
    pub fn configure(&mut self, patch: ViewConfigPatch, cx: &mut Context<Self>) -> ConfigOutcome {
        let theme_changed = match patch
            .theme
            .resolve(|| ThemeSource::Explicit(Box::default()))
        {
            Some(ThemeSource::Explicit(theme)) if self.follow_app_theme || self.theme != *theme => {
                self.theme = *theme;
                self.follow_app_theme = false;
                true
            }
            Some(ThemeSource::FollowApp) if !self.follow_app_theme => {
                self.follow_app_theme = true;
                true
            }
            _ => false,
        };
        let font_changed = if theme_changed {
            let font = self.active_theme(cx).ui.font_family;
            let changed = font != self.last_ui_font_family;
            self.last_ui_font_family = font;
            changed
        } else {
            false
        };
        let mut changed = theme_changed;
        changed |= self.flow.configure_presentation(
            patch.style_override.optional(),
            patch.chrome_metrics.resolve(BlockChromeMetrics::default),
            font_changed,
        );
        if let Some(enabled) = patch
            .emit_hover_events
            .resolve(|| false)
            .filter(|value| *value != self.emit_hover_events)
        {
            self.emit_hover_events = enabled;
            changed = true;
        }
        if let Some(enabled) = patch
            .open_external_links
            .resolve(|| true)
            .filter(|value| *value != self.open_external_links)
        {
            self.open_external_links = enabled;
            changed = true;
        }
        if let Some(policy) = patch
            .policy
            .resolve(InteractionPolicy::viewer)
            .filter(|value| *value != self.policy)
        {
            self.apply_policy(policy, cx);
            changed = true;
        }
        changed |= self.configure_completion_menu(
            patch.completion.resolve(CompletionMenuConfig::default),
            patch.completion_renderer.optional(),
            cx,
        );
        if changed {
            cx.notify();
            ConfigOutcome::Changed
        } else {
            ConfigOutcome::Unchanged
        }
    }

    /// Returns the hosted document without permitting mutation outside view commands.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Returns the configured switches, including children currently masked by a parent.
    pub const fn policy(&self) -> InteractionPolicy {
        self.policy
    }

    /// Configures the host resolver for linked inline images. Bundled images need no provider.
    pub fn with_asset_provider(mut self, provider: impl AssetProvider) -> Self {
        self.asset_provider = Some(Arc::new(provider));
        self
    }

    /// Replaces or clears the [`AssetProvider`], clearing cached decoded images.
    pub fn set_asset_provider(
        &mut self,
        provider: Option<Arc<dyn AssetProvider>>,
        cx: &mut Context<Self>,
    ) {
        self.asset_provider = provider;
        self.asset_cache.clear();
        self.asset_tasks.clear();
        cx.notify();
    }

    /// Evicts `asset_id` from the image cache so the next paint reloads it.
    pub fn invalidate_asset(&mut self, asset_id: &ImageAssetId, cx: &mut Context<Self>) {
        self.asset_cache.remove(asset_id);
        self.asset_tasks.remove(asset_id);
        cx.notify();
    }

    /// Returns the current cached load state for `asset_id`, if any.
    pub fn asset_state(&self, asset_id: &ImageAssetId) -> Option<&LoadedAsset> {
        self.asset_cache.get(asset_id)
    }

    /// Clears all cached decoded images.
    pub fn clear_asset_cache(&mut self, cx: &mut Context<Self>) {
        self.asset_cache.clear();
        self.asset_tasks.clear();
        cx.notify();
    }

    /// Returns the cached state, starting a background task for an uncached bundled image or
    /// a linked image with a configured provider.
    pub(crate) fn resolve_or_request_image(
        &mut self,
        asset_id: &ImageAssetId,
        cx: &mut Context<Self>,
    ) -> Option<LoadedAsset> {
        if let Some(existing) = self.asset_cache.get(asset_id) {
            return Some(existing.clone());
        }
        let provider = match asset_id.source() {
            ImageAssetSource::Linked(_) => Some(self.asset_provider.as_ref()?.clone()),
            ImageAssetSource::Bundled(_) => None,
        };
        let key = asset_id.clone();
        self.asset_cache.insert(key.clone(), LoadedAsset::Loading);
        let svg_renderer = cx.svg_renderer();
        let key_for_decode = key.clone();
        let key_for_task = key.clone();
        let task = cx.spawn(async move |weak_view, cx| {
            let decoded_result = cx
                .background_executor()
                .spawn(async move {
                    let raw = match provider {
                        Some(provider) => provider.load_image(&key_for_decode).await?,
                        None => decode_bundled_image(&key_for_decode)?,
                    };
                    decode_image_asset(&key_for_decode, raw, svg_renderer)
                })
                .await;
            if let Err(error) = weak_view.update(cx, |view, cx| {
                view.asset_tasks.remove(&key_for_task);
                match decoded_result {
                    Ok(image) => {
                        view.asset_cache
                            .insert(key_for_task, LoadedAsset::Ready(image));
                    }
                    Err(error) => {
                        view.asset_cache
                            .insert(key_for_task, LoadedAsset::Failed(error));
                    }
                }
                cx.notify();
            }) {
                // View was dropped before the async image load completed.
                let _ = error;
            }
        });
        self.asset_tasks.insert(key, task);
        Some(LoadedAsset::Loading)
    }

    /// Dismisses any open smart chip popover.
    pub fn dismiss_chip_popover(&mut self, cx: &mut Context<Self>) {
        if self.active_chip_popover.take().is_some() {
            cx.notify();
        }
    }

    /// Registers or replaces an anchored Layer A overlay identified by [`OverlaySpec::id`].
    pub fn set_overlay(&mut self, spec: OverlaySpec, cx: &mut Context<Self>) {
        self.overlays.set(spec);
        cx.notify();
    }

    /// Removes the anchored Layer A overlay matching `id`, returning true when one was active.
    pub fn remove_overlay(&mut self, id: &OverlayId, cx: &mut Context<Self>) -> bool {
        if self.overlays.remove(id) {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Returns true when an anchored Layer A overlay with `id` is currently registered.
    pub fn has_overlay(&self, id: &OverlayId) -> bool {
        self.overlays.contains(id)
    }

    /// Removes all registered Layer A overlays.
    pub fn clear_overlays(&mut self, cx: &mut Context<Self>) {
        let had_completion = self.completion.active_session.take().is_some();
        if self.overlays.clear() || had_completion {
            cx.notify();
        }
    }

    pub(crate) fn dismiss_overlays_where(
        &mut self,
        mut should_dismiss: impl FnMut(&OverlaySpec) -> bool,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.retain(|spec| !should_dismiss(spec)) {
            if !self.overlays.contains(&OverlayId::new(
                crate::gpui::overlay::COMPLETION_MENU_OVERLAY_ID,
            )) {
                self.completion.active_session = None;
            }
            cx.notify();
        }
    }

    fn route_overlay_key(
        &mut self,
        action: OverlayKeyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OverlayKeyResult {
        if self.ime_preedit.is_some() {
            return OverlayKeyResult::PassThrough;
        }
        let Some(handler) = self.overlays.top_key_handler() else {
            return OverlayKeyResult::PassThrough;
        };
        match handler.try_borrow_mut() {
            Ok(mut callback) => (callback)(action, self, window, cx),
            Err(_) => OverlayKeyResult::PassThrough,
        }
    }

    /// Builds the GPUI [`ClipboardItem`] for the active selection, carrying plain text plus
    /// HTML and versioned structured fragment metadata for same-process rich paste.
    pub fn clipboard_item_for_selection(&self) -> Option<ClipboardItem> {
        if let Some(source) = self.source_buffer() {
            let range = self.source_selection()?;
            return (!range.is_empty())
                .then(|| ClipboardItem::new_string(source.text()[range].to_owned()));
        }
        let fragment = self.query(crate::model::query::SelectedFragment)?;
        let formatter = clipboard::ComponentClipboardFormatter::new(self);
        let plain_text = fragment.to_plain_text_with(&formatter);
        let html = fragment.to_html_with(&formatter);
        let mut structured = fragment;
        clipboard::attach_component_definitions(&self.document.components, &mut structured);
        let mut metadata_map = serde_json::Map::new();
        metadata_map.insert(
            CLIPBOARD_HTML_METADATA_KEY.to_owned(),
            serde_json::Value::String(html),
        );
        if let Ok(fragment_json) = structured.to_versioned_json() {
            metadata_map.insert(
                CLIPBOARD_FRAGMENT_METADATA_KEY.to_owned(),
                serde_json::Value::String(fragment_json),
            );
        }
        let metadata = serde_json::Value::Object(metadata_map).to_string();
        Some(ClipboardItem::new_string_with_metadata(
            plain_text, metadata,
        ))
    }

    /// Pastes a GPUI [`ClipboardItem`] through the user command dispatch path.
    ///
    /// When `plain_text_only` is `true` (or rich paste is disabled by policy), private clipboard
    /// metadata is ignored and only plain text is dispatched.
    pub fn paste_clipboard_item(
        &mut self,
        item: &ClipboardItem,
        plain_text_only: bool,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        let plain_text = item.text();
        if self.source.is_none() && !plain_text_only && self.policy.can_paste_rich_text() {
            let html = extract_clipboard_html(item);
            if let Some(fragment) = extract_clipboard_fragment(item) {
                return self.dispatch_command(
                    RichCommand::PasteFragment {
                        fragment,
                        html_fallback: html,
                        plain_text,
                    },
                    cx,
                );
            }
            if let Some(html) = html {
                return self.dispatch_command(RichCommand::PasteHtml { html, plain_text }, cx);
            }
        }
        if let Some(text) = plain_text {
            self.dispatch_command(RichCommand::PasteText(text), cx)
        } else {
            CommandOutcome::NoOp
        }
    }

    fn handle_paste_action(
        &mut self,
        plain_text_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.policy.editing.enabled {
            return;
        }
        if let Some(item) = cx.read_from_clipboard() {
            self.ime_preedit = None;
            self.paste_clipboard_item(&item, plain_text_only, cx);
            return;
        }
        // Web browsers expose clipboard reads asynchronously behind user activation.
        let read = cx.read_from_clipboard_async();
        let target_revision = self.document_revision;
        let target_selection = self.selection.clone();
        self._paste_task = cx.spawn_in(window, async move |weak_view, cx| match read.await {
            Ok(Some(item)) => {
                if weak_view
                    .update_in(cx, |view, window, cx| {
                        if view.policy.editing.enabled
                            && view.focus_handle.is_focused(window)
                            && view.document_revision == target_revision
                            && view.selection == target_selection
                        {
                            view.ime_preedit = None;
                            view.paste_clipboard_item(&item, plain_text_only, cx);
                        }
                    })
                    .is_err()
                {
                    // View was dropped before the asynchronous clipboard read completed.
                }
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("rich-gpui: failed to read clipboard for paste: {error}");
            }
        });
    }

    /// Encodes the current [`Document`] using a dynamically looked-up [`DynamicDocumentCodec`].
    pub fn export_document_dynamic(
        &self,
        codec: &dyn DynamicDocumentCodec,
    ) -> Result<String, CodecError> {
        codec.encode_raw(&self.document)
    }

    /// Replaces the displayed [`Document`], resetting selection, undo history, and layout cache.
    pub fn replace_document(&mut self, document: Document, cx: &mut Context<Self>) {
        self.source = None;
        self.document = document;
        self.document_revision = self.document_revision.wrapping_add(1);
        self._paste_task = Task::ready(());
        self.history = History::default();
        self.flow.cache.clear();
        self.flow.clear_heading_collapsed_overrides();
        self.flow.set_source_hidden_blocks(Vec::new());
        self.extensions.clear_resolved_caches();
        self.extension_diagnostics.clear();
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
        self.ime_preedit = None;
        self.navigation = navigation::NavigationState::default();
        self.pending_reveal = None;
        self.pending_input_rule_undo = None;
        self.selected_image = None;
        self.image_resize_drag = None;
        self.active_chip_popover = None;
        self.overlays.clear();
        self.completion.active_session = None;
        self.table_column_drag = None;
        self.canvas_drag = None;
        self.external_drag_position = None;
        self.update_canvas_hover(None, cx);
        self.update_selection(None, cx);
        self.resync_layout_with_anchor(None);
        cx.notify();
    }

    /// Applies an incoming CRDT [`SyncDelta`] through `bridge` without recording into local undo
    /// history or re-broadcasting to remote peers. Returns true when the document changed.
    pub fn apply_remote_sync_delta(
        &mut self,
        bridge: &mut CrdtSyncBridge,
        delta: &SyncDelta,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.source.is_some() {
            return false;
        }
        let Some(transaction) = bridge.apply_remote_delta(delta, &self.document) else {
            return false;
        };
        bridge.set_applying_remote(true);
        let change_set = self.apply_transaction(transaction, false, cx);
        bridge.set_applying_remote(false);
        !change_set.dirty_blocks.is_empty() || change_set.structure_changed
    }

    /// Returns metadata describing the active table cell or selection, if any.
    pub fn active_table_context(&self) -> Option<ActiveTableContext> {
        crate::model::query::compute_active_table_context(&self.document, self.selection.as_ref())
    }

    /// Builder method configuring a render-time [`FontResolver`] for mapping `(font_family, weight, italic)`
    /// into custom GPUI [`Font`]s without mutating the underlying [`Document`].
    pub fn with_font_resolver(
        mut self,
        resolver: impl Fn(&ShaperRunSpec, &Window) -> Option<Font> + 'static,
    ) -> Self {
        self.font_resolver = Some(Box::new(resolver));
        self
    }

    /// Replaces or clears the render-time [`FontResolver`], invalidating cached block layouts.
    pub fn set_font_resolver(
        &mut self,
        resolver: Option<Box<FontResolver>>,
        cx: &mut Context<Self>,
    ) {
        self.font_resolver = resolver;
        self.flow.invalidate_all();
        cx.notify();
    }

    /// Builder method attaching a [`ThemeCustomizer`] applied after resolving the active theme.
    pub fn with_theme_customizer(
        mut self,
        customizer: impl Fn(&mut RichTheme, &App) + 'static,
    ) -> Self {
        self.theme_customizer = Some(Rc::new(customizer));
        self
    }

    /// Builder method configuring placeholder text shown when the document has a single empty
    /// paragraph.
    pub fn with_placeholder(mut self, placeholder: impl Into<gpui_kit::SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Updates or clears the empty-document placeholder text.
    pub fn set_placeholder(
        &mut self,
        placeholder: Option<gpui_kit::SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder;
        cx.notify();
    }

    /// Returns the configured empty-document placeholder text, if any.
    pub fn placeholder(&self) -> Option<&str> {
        self.placeholder.as_deref()
    }

    /// Builder method overriding the default smart chip popover UI.
    pub fn with_smart_chip_popover_renderer(mut self, renderer: SmartChipPopoverRenderer) -> Self {
        self.smart_chip_popover_renderer = Some(renderer);
        self
    }

    /// Replaces or clears the custom [`SmartChipPopoverRenderer`].
    pub fn set_smart_chip_popover_renderer(
        &mut self,
        renderer: Option<SmartChipPopoverRenderer>,
        cx: &mut Context<Self>,
    ) {
        self.smart_chip_popover_renderer = renderer;
        cx.notify();
    }

    /// Builder method overriding the default component dropdown menu UI.
    pub fn with_dropdown_menu_renderer(mut self, renderer: DropdownMenuRenderer) -> Self {
        self.dropdown_menu_renderer = Some(renderer);
        self
    }

    /// Replaces or clears the custom [`DropdownMenuRenderer`].
    pub fn set_dropdown_menu_renderer(
        &mut self,
        renderer: Option<DropdownMenuRenderer>,
        cx: &mut Context<Self>,
    ) {
        self.dropdown_menu_renderer = renderer;
        cx.notify();
    }

    /// Returns the active view-only [`StyleSheet`] overlay, if any.
    pub fn style_override(&self) -> Option<&StyleSheet> {
        self.flow.style_override()
    }

    /// Resolves the effective [`StyleSheet`] for layout and presentation queries by merging any
    /// view-level overlay onto [`Document::stylesheet`].
    pub fn effective_stylesheet(&self) -> std::borrow::Cow<'_, StyleSheet> {
        self.flow.effective_stylesheet(&self.document.stylesheet)
    }

    /// Returns the active [`BlockChromeMetrics`] used by this view's layout engine.
    pub const fn chrome_metrics(&self) -> BlockChromeMetrics {
        self.flow.chrome_metrics()
    }

    /// Builder method attaching a [`CommandMiddleware`] hook.
    pub fn with_middleware(mut self, middleware: impl CommandMiddleware + 'static) -> Self {
        self.add_middleware(middleware);
        self
    }

    /// Registers a [`CommandMiddleware`] hook executed in registration order.
    pub fn add_middleware(&mut self, middleware: impl CommandMiddleware + 'static) -> MiddlewareId {
        let id = MiddlewareId(self.next_middleware_id);
        self.next_middleware_id = self.next_middleware_id.wrapping_add(1);
        self.middleware.push((id, Box::new(middleware)));
        id
    }

    /// Removes a previously registered [`CommandMiddleware`] by its [`MiddlewareId`].
    pub fn remove_middleware(&mut self, id: MiddlewareId) -> bool {
        let previous_len = self.middleware.len();
        self.middleware.retain(|(entry_id, _)| *entry_id != id);
        self.middleware.len() != previous_len
    }

    /// Builder method attaching an ephemeral [`DecorationProvider`].
    pub fn with_decoration_provider(mut self, provider: impl DecorationProvider + 'static) -> Self {
        self.add_decoration_provider(provider);
        self
    }

    /// Registers an ephemeral [`DecorationProvider`] feeding paint Layers 2, 4, and 5.
    pub fn add_decoration_provider(
        &mut self,
        provider: impl DecorationProvider + 'static,
    ) -> DecorationProviderId {
        let id = DecorationProviderId(self.next_decoration_provider_id);
        self.next_decoration_provider_id = self.next_decoration_provider_id.wrapping_add(1);
        self.decoration_providers.push((id, Box::new(provider)));
        id
    }

    /// Removes a previously registered [`DecorationProvider`].
    pub fn remove_decoration_provider(&mut self, id: DecorationProviderId) -> bool {
        let previous_len = self.decoration_providers.len();
        self.decoration_providers
            .retain(|(entry_id, _)| *entry_id != id);
        self.decoration_providers.len() != previous_len
    }

    /// Schedules a repaint so dynamic [`DecorationProvider`]s re-evaluate visible blocks.
    pub fn invalidate_decorations(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// Borrows the view's [`ExtensionRegistry`] immutably.
    ///
    /// Mutations must go through [`Self::register_block_renderer`],
    /// [`Self::register_inline_renderer`], and related methods so layout and payload caches are
    /// invalidated consistently.
    pub fn extensions(&self) -> &ExtensionRegistry {
        &self.extensions
    }

    /// Returns validation diagnostics collected for visible registered custom nodes on the most
    /// recent prepaint pass.
    pub(super) fn extension_diagnostics(&self) -> &[ExtensionDiagnostic] {
        &self.extension_diagnostics
    }

    /// Installs an [`ExtensionPlugin`] bundle (renderers, commands, and queries) onto this view.
    pub fn install_extension<P: ExtensionPlugin>(
        &mut self,
        plugin: P,
        cx: &mut Context<Self>,
    ) -> Result<(), ExtensionRegistrationError> {
        plugin.install(self, cx)
    }

    /// Invalidates cached layout for `block_id` without modifying [`Document`] or undo history,
    /// then schedules a repaint so stateful or async custom renderers can resize cleanly.
    pub fn invalidate_block_layout(&mut self, block_id: BlockId, cx: &mut Context<Self>) {
        self.flow.invalidate_block(&self.document, block_id);
        cx.notify();
    }

    /// Registers a spec-bound [`BlockRenderer`], invalidates cached layouts, and schedules repaint.
    pub fn register_block_renderer<R: BlockRenderer>(
        &mut self,
        renderer: R,
        cx: &mut Context<Self>,
    ) -> Result<(), ExtensionRegistrationError> {
        self.extensions.register_block(renderer)?;
        self.extensions.clear_resolved_caches();
        self.extension_diagnostics.clear();
        self.flow.invalidate_all();
        cx.notify();
        Ok(())
    }

    /// Registers a spec-bound [`InlineRenderer`], invalidates cached layouts, and schedules repaint.
    pub fn register_inline_renderer<R: InlineRenderer>(
        &mut self,
        renderer: R,
        cx: &mut Context<Self>,
    ) -> Result<(), ExtensionRegistrationError> {
        self.extensions.register_inline(renderer)?;
        self.extensions.clear_resolved_caches();
        self.extension_diagnostics.clear();
        self.flow.invalidate_all();
        cx.notify();
        Ok(())
    }

    /// Unregisters the [`BlockRenderer`] for [`BlockSpec`] `S` and invalidates cached layouts.
    pub fn unregister_block_renderer<S: BlockSpec>(&mut self, cx: &mut Context<Self>) -> bool {
        let removed = self.extensions.unregister_block::<S>();
        if removed {
            self.extensions.clear_resolved_caches();
            self.extension_diagnostics.clear();
            self.flow.invalidate_all();
            cx.notify();
        }
        removed
    }

    /// Unregisters the [`InlineRenderer`] for [`InlineSpec`] `S` and invalidates cached layouts.
    pub fn unregister_inline_renderer<S: InlineSpec>(&mut self, cx: &mut Context<Self>) -> bool {
        let removed = self.extensions.unregister_inline::<S>();
        if removed {
            self.extensions.clear_resolved_caches();
            self.extension_diagnostics.clear();
            self.flow.invalidate_all();
            cx.notify();
        }
        removed
    }

    /// Registers a handler for a [`ReadOnly`] [`ExtensionCommand`].
    pub fn register_read_command<C>(
        &mut self,
        handler: impl Fn(&C, &ReadCommandContext<'_>) -> ReadCommandOutcome + 'static,
    ) -> Result<(), ExtensionRegistrationError>
    where
        C: ExtensionCommand<Effect = ReadOnly>,
    {
        self.extensions.register_read_command::<C>(handler)
    }

    /// Registers a transaction planner for an [`Edit`] [`ExtensionCommand`].
    pub fn register_edit_command<C>(
        &mut self,
        handler: impl Fn(&C, &mut EditCommandContext<'_>) -> Option<Transaction> + 'static,
    ) -> Result<(), ExtensionRegistrationError>
    where
        C: ExtensionCommand<Effect = Edit>,
    {
        self.extensions.register_edit_command::<C>(handler)
    }

    /// Unregisters a typed [`ExtensionCommand`] handler.
    pub fn unregister_command<C: ExtensionCommand>(&mut self) -> bool {
        self.extensions.unregister_command::<C>()
    }

    /// Dispatches a user-initiated typed [`ExtensionCommand`] through middleware, policy, and events.
    pub fn dispatch_extension_command<C: ExtensionCommand>(
        &mut self,
        command: C,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        self.dispatch_command(RichCommand::extension(command), cx)
    }

    /// Dispatches a programmatic typed [`ExtensionCommand`], bypassing user-only policy gates.
    pub fn dispatch_programmatic_extension_command<C: ExtensionCommand>(
        &mut self,
        command: C,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        self.dispatch_programmatic_command(RichCommand::extension(command), cx)
    }

    /// Applies feature switches and cancels transient interactions that are no longer enabled.
    fn apply_policy(&mut self, policy: InteractionPolicy, cx: &mut Context<Self>) {
        self.policy = policy;
        if !self.canvas_drag_allowed() {
            self.cancel_canvas_drag(cx);
        }
        if !policy.editing.enabled {
            self.ime_preedit = None;
            if self
                .completion
                .active_session
                .as_ref()
                .is_some_and(|session| {
                    session
                        .merged_items
                        .iter()
                        .all(|entry| entry.item.accept.requires_editing())
                })
            {
                self.dismiss_completion(cx);
            }
        }
        if !policy.can_apply_input_rules() {
            self.pending_input_rule_undo = None;
        }
        if !policy.can_resize_images() {
            self.selected_image = None;
            self.image_resize_drag = None;
            self.hovered_image_handle = None;
        }
        if !policy.can_resize_table_columns() {
            self.table_column_drag = None;
            self.hovered_column_divider = None;
        }
        if !policy.can_activate_smart_chips() {
            self.pending_chip = None;
            self.active_chip_popover = None;
        }
        if !policy.can_open_links() {
            self.pending_link = None;
        }
        if !policy.can_copy_code() {
            self.copied_code_block = None;
        }
        if !policy.can_select() {
            self.ime_preedit = None;
            self.dragging = false;
            self.drag_anchor_pos = None;
            self.pending_footnote = None;
            self.update_selection(None, cx);
        }
        self.hovered_pointer = false;
        if policy.should_show_caret() && self.was_focused {
            self.reset_caret_blink(cx);
        } else if !policy.should_show_caret() {
            self.stop_caret_blink();
        }
    }

    /// Replaces or clears the [`ThemeCustomizer`] applied after resolving the active theme.
    pub fn set_theme_customizer(
        &mut self,
        customizer: Option<ThemeCustomizer>,
        cx: &mut Context<Self>,
    ) {
        self.theme_customizer = customizer;
        cx.notify();
    }

    /// Resolves the active [`RichTheme`] for painting, honoring the configured [`ThemeSource`]
    /// and any registered [`ThemeCustomizer`].
    pub fn active_theme(&self, cx: &App) -> RichTheme {
        let mut resolved = if self.follow_app_theme {
            RichTheme::from_app(cx)
        } else {
            self.theme.clone()
        };
        if let Some(customizer) = &self.theme_customizer {
            customizer(&mut resolved, cx);
        }
        resolved
    }

    /// Tracks focus transitions from `RichDocumentElement::prepaint` to drive caret blinking
    /// and clean up ephemeral IME composition state on blur.
    pub(crate) fn sync_focus_state(&mut self, focused: bool, cx: &mut Context<Self>) {
        if focused == self.was_focused {
            return;
        }
        self.was_focused = focused;
        if focused {
            if self.policy.should_show_caret() {
                self.reset_caret_blink(cx);
            }
        } else {
            self.ime_preedit = None;
            self.last_ime_anchor = None;
            self.stop_caret_blink();
            self.dismiss_overlays_where(|spec| spec.dismiss.on_blur, cx);
        }
    }

    /// Resets the caret to visible and restarts the blink cadence according to `gpui_kit::base::Theme`.
    pub fn reset_caret_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self.caret_visible = true;
        if !self.policy.should_show_caret() {
            self._blink_task = Task::ready(());
            return;
        }

        let blink_policy = gpui_kit::base::Theme::global(cx).cursor_blink;
        let Some(interval) = blink_policy
            .interval()
            .filter(|duration| !duration.is_zero())
        else {
            self._blink_task = Task::ready(());
            return;
        };
        let idle_timeout = blink_policy
            .idle_timeout()
            .filter(|duration| !duration.is_zero());
        let epoch = self.blink_epoch;
        let started_at = cx.background_executor().now();

        self._blink_task = cx.spawn(async move |weak_view, cx| {
            let mut next_delay = CARET_BLINK_PAUSE_DELAY;
            loop {
                cx.background_executor().timer(next_delay).await;
                let keep_running = weak_view
                    .update(cx, |view, cx| {
                        if view.blink_epoch != epoch
                            || !view.was_focused
                            || !view.policy.should_show_caret()
                        {
                            return false;
                        }
                        if let Some(timeout) = idle_timeout
                            && cx
                                .background_executor()
                                .now()
                                .saturating_duration_since(started_at)
                                >= timeout
                        {
                            view.caret_visible = true;
                            cx.notify();
                            return false;
                        }
                        view.caret_visible = !view.caret_visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_running {
                    break;
                }
                next_delay = interval;
            }
        });
    }

    fn stop_caret_blink(&mut self) {
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self._blink_task = Task::ready(());
        self.caret_visible = false;
    }

    fn apply_zoom(&mut self, target_zoom: f32, cx: &mut Context<Self>) -> CommandOutcome {
        self.apply_zoom_at(target_zoom, None, cx)
    }

    fn apply_zoom_at(
        &mut self,
        target_zoom: f32,
        viewport_point: Option<Point>,
        cx: &mut Context<Self>,
    ) -> CommandOutcome {
        if !target_zoom.is_finite() {
            return CommandOutcome::NoOp;
        }
        let clamped = target_zoom.clamp(0.5, 2.0);
        if (clamped - self.zoom).abs() < 0.001 {
            return CommandOutcome::NoOp;
        }
        let ratio = clamped / self.zoom;
        let point = viewport_point.filter(|point| point.x.is_finite() && point.y.is_finite());
        let anchor = self
            .flow
            .capture_anchor(self.scroll_y + point.map_or(0.0, |point| point.y))
            .map(|mut anchor| {
                if let Some(point) = point {
                    anchor.local_y_offset = anchor.local_y_offset * ratio - point.y;
                }
                anchor
            });
        if let Some(point) = point {
            let width = self.last_viewport_bounds.size.width.into();
            let layout = &self.document.config;
            let before = resolve_horizontal_metrics(width, layout, self.zoom);
            let after = resolve_horizontal_metrics(width, layout, clamped);
            self.scroll_x =
                after.column_x + (self.scroll_x + point.x - before.column_x) * ratio - point.x;
        }
        self.zoom = clamped;
        self.resync_layout_with_anchor(anchor);
        cx.notify();
        CommandOutcome::Executed
    }

    fn resync_layout_with_anchor(&mut self, anchor: Option<crate::layout::flow::ScrollAnchor>) {
        let viewport_width: f32 = self.last_viewport_bounds.size.width.into();
        let viewport_height: f32 = self.last_viewport_bounds.size.height.into();
        if viewport_width <= 1.0 {
            return;
        }
        self.flow
            .sync_document(&self.document, viewport_width, self.zoom);
        if let Some(captured) = anchor {
            self.scroll_y = self.flow.restore_anchor(captured, viewport_height);
        }
        let horizontal =
            resolve_horizontal_metrics(viewport_width, &self.document.config, self.zoom);
        let max_scroll_x = (horizontal.canvas_width - viewport_width).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_scroll_x);
    }

    /// Returns the last painted window-space bounds of the document viewport, or `None` before
    /// the first layout pass.
    pub(super) fn viewport_bounds(&self) -> Option<Bounds<Pixels>> {
        let width: f32 = self.last_viewport_bounds.size.width.into();
        let height: f32 = self.last_viewport_bounds.size.height.into();
        (width > 1.0 && height > 1.0).then_some(self.last_viewport_bounds)
    }

    /// Returns the window-space bounds of the active caret (or focus edge of a range selection)
    /// using the latest cached block layout, suitable for anchoring popovers or slash menus.
    fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        let viewport = self.viewport_bounds()?;
        let viewport_width: f32 = viewport.size.width.into();
        let (focus, affinity) = match self.selection.as_ref()? {
            DocumentSelection::Text {
                focus, affinity, ..
            } => (focus.clone(), *affinity),
            DocumentSelection::TableCells {
                table_id,
                focus_cell,
                ..
            } => (
                self.first_pos_in_table_cell(*table_id, *focus_cell)?,
                Affinity::Downstream,
            ),
        };
        let canvas_rect = self.flow.cached_caret_rect(
            &focus,
            affinity,
            &self.document,
            viewport_width,
            self.zoom,
        )?;
        Some(self.canvas_rect_to_window(canvas_rect))
    }

    /// Returns window-space rectangles covering the active text or table-cell selection using
    /// the latest cached block layouts.
    fn selection_rects(&self) -> Vec<Bounds<Pixels>> {
        let Some(viewport) = self.viewport_bounds() else {
            return Vec::new();
        };
        let Some(selection) = self.selection.as_ref() else {
            return Vec::new();
        };
        let viewport_width: f32 = viewport.size.width.into();
        self.flow
            .cached_selection_rects(selection, &self.document, viewport_width, self.zoom)
            .into_iter()
            .map(|rect| self.canvas_rect_to_window(rect))
            .collect()
    }

    /// Returns the window-space bounding box of the active selection (falling back to
    /// [`Self::caret_bounds`] when collapsed), suitable for anchoring floating toolbars.
    fn selection_bounds(&self) -> Option<Bounds<Pixels>> {
        let rects = self.selection_rects();
        let Some(first) = rects.first() else {
            return self.caret_bounds();
        };
        let mut min_x: f32 = first.origin.x.into();
        let mut min_y: f32 = first.origin.y.into();
        let mut max_x: f32 = min_x + f32::from(first.size.width);
        let mut max_y: f32 = min_y + f32::from(first.size.height);
        for rect in rects.iter().skip(1) {
            let x: f32 = rect.origin.x.into();
            let y: f32 = rect.origin.y.into();
            let right = x + f32::from(rect.size.width);
            let bottom = y + f32::from(rect.size.height);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(right);
            max_y = max_y.max(bottom);
        }
        Some(Bounds::new(
            point(px(min_x), px(min_y)),
            size(px((max_x - min_x).max(0.0)), px((max_y - min_y).max(0.0))),
        ))
    }

    fn canvas_rect_to_window(&self, rect: Rect) -> Bounds<Pixels> {
        let origin_x: f32 = self.last_viewport_bounds.origin.x.into();
        let origin_y: f32 = self.last_viewport_bounds.origin.y.into();
        Bounds::new(
            point(
                px(origin_x + rect.x - self.scroll_x),
                px(origin_y + rect.y - self.scroll_y),
            ),
            size(px(rect.width), px(rect.height)),
        )
    }

    fn handle_tab_action(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(context) = self.active_table_context() {
            let at_final_cell = forward
                && matches!(
                    self.document.next_table_cell_pos(
                        context.table_id,
                        context.row,
                        context.cell_index,
                        true,
                    ),
                    Some(crate::model::transaction::TableCellStep::AtBoundary)
                );
            if at_final_cell && self.policy.editing.enabled {
                self.dispatch_command(RichCommand::InsertTableRow { after: true }, cx);
            } else {
                self.dispatch_command(RichCommand::NavigateTableCell { forward }, cx);
            }
            return;
        }
        let command = if forward {
            RichCommand::Indent
        } else {
            RichCommand::Outdent
        };
        self.dispatch_command(command, cx);
    }

    fn handle_page_scroll_action(&mut self, scroll_up: bool, cx: &mut Context<Self>) {
        let viewport_height: f32 = self.last_viewport_bounds.size.height.into();
        if viewport_height <= 0.0 {
            return;
        }
        self.dismiss_overlays_where(|spec| spec.dismiss.on_scroll, cx);
        let delta_y = if scroll_up {
            viewport_height
        } else {
            -viewport_height
        };
        self.dispatch_command(
            RichCommand::ScrollBy {
                delta_x: 0.0,
                delta_y,
            },
            cx,
        );
    }

    fn window_point_to_canvas(&self, position: GpuiPoint<Pixels>) -> Point {
        let origin_x: f32 = self.last_viewport_bounds.origin.x.into();
        let origin_y: f32 = self.last_viewport_bounds.origin.y.into();
        let px_x: f32 = position.x.into();
        let px_y: f32 = position.y.into();
        Point::new(
            px_x - origin_x + self.scroll_x,
            px_y - origin_y + self.scroll_y,
        )
    }
}

impl Focusable for RichDocumentView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for RichDocumentView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context(RICH_DOCUMENT_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Copy, _window, cx| {
                this.dispatch_command(RichCommand::CopySelection, cx);
            }))
            .on_action(cx.listener(|this, _: &Cut, _window, cx| {
                if !this.policy.editing.enabled {
                    return;
                }
                if this.dispatch_command(RichCommand::CopySelection, cx) == CommandOutcome::Executed
                {
                    this.dispatch_command(
                        RichCommand::Delete {
                            direction: MoveDirection::Backward,
                            unit: MoveUnit::Grapheme,
                        },
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                this.handle_paste_action(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PastePlainText, window, cx| {
                this.handle_paste_action(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _window, cx| {
                this.dispatch_command(RichCommand::SelectAll, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearSelection, window, cx| {
                if this.cancel_canvas_drag(cx) {
                    return;
                }
                if this.route_overlay_key(OverlayKeyAction::Escape, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.dispatch_command(RichCommand::ClearSelection, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _window, cx| {
                this.dispatch_command(RichCommand::AdjustZoom(0.1), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _window, cx| {
                this.dispatch_command(RichCommand::AdjustZoom(-0.1), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _window, cx| {
                this.dispatch_command(RichCommand::ResetZoom, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleDebugOverlay, _window, cx| {
                this.dispatch_command(RichCommand::ToggleDebugOverlay, cx);
            }))
            .on_action(cx.listener(|this, _: &Undo, _window, cx| {
                this.dispatch_command(RichCommand::Undo, cx);
            }))
            .on_action(cx.listener(|this, _: &Redo, _window, cx| {
                this.dispatch_command(RichCommand::Redo, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveLeft, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::Left, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::Grapheme,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveRight, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::Right, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::Grapheme,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::Up, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Up,
                        unit: MoveUnit::Line,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::Down, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Down,
                        unit: MoveUnit::Line,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::Grapheme,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectRight, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::Grapheme,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectUp, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Up,
                        unit: MoveUnit::Line,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectDown, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Down,
                        unit: MoveUnit::Line,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveWordLeft, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::Word,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveWordRight, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::Word,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectWordLeft, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::Word,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectWordRight, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::Word,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveLineStart, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::LineBoundary,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveLineEnd, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::LineBoundary,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectLineStart, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::LineBoundary,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectLineEnd, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::LineBoundary,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveDocStart, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::DocumentBoundary,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &MoveDocEnd, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::DocumentBoundary,
                        extend_selection: false,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectDocStart, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::DocumentBoundary,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SelectDocEnd, _window, cx| {
                this.dispatch_command(
                    RichCommand::MoveCaret {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::DocumentBoundary,
                        extend_selection: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &Backspace, _window, cx| {
                this.dispatch_command(
                    RichCommand::Delete {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::Grapheme,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &Delete, _window, cx| {
                this.dispatch_command(
                    RichCommand::Delete {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::Grapheme,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &BackspaceWord, _window, cx| {
                this.dispatch_command(
                    RichCommand::Delete {
                        direction: MoveDirection::Backward,
                        unit: MoveUnit::Word,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &DeleteWord, _window, cx| {
                this.dispatch_command(
                    RichCommand::Delete {
                        direction: MoveDirection::Forward,
                        unit: MoveUnit::Word,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &Enter, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::Enter, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.dispatch_command(RichCommand::SplitBlock, cx);
            }))
            .on_action(cx.listener(|this, _: &ExitBlock, _window, cx| {
                this.dispatch_command(RichCommand::ExitBlock, cx);
            }))
            .on_action(cx.listener(|this, _: &SoftBreak, _window, cx| {
                this.dispatch_command(RichCommand::InsertSoftBreak, cx);
            }))
            .on_action(cx.listener(|this, _: &Indent, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::Tab, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.handle_tab_action(true, cx);
            }))
            .on_action(cx.listener(|this, _: &Outdent, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::ShiftTab, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.handle_tab_action(false, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleBold, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::Bold), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleItalic, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::Italic), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleUnderline, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::Underline), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleStrikethrough, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::Strikethrough), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleInlineCode, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::InlineCode), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSuperscript, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::Superscript), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSubscript, _window, cx| {
                this.dispatch_command(RichCommand::ToggleMark(MarkKind::Subscript), cx);
            }))
            .on_action(cx.listener(|this, _: &SetHeading1, _window, cx| {
                this.dispatch_command(RichCommand::SetHeading(Some(1)), cx);
            }))
            .on_action(cx.listener(|this, _: &SetHeading2, _window, cx| {
                this.dispatch_command(RichCommand::SetHeading(Some(2)), cx);
            }))
            .on_action(cx.listener(|this, _: &SetHeading3, _window, cx| {
                this.dispatch_command(RichCommand::SetHeading(Some(3)), cx);
            }))
            .on_action(cx.listener(|this, _: &SetParagraph, _window, cx| {
                this.dispatch_command(RichCommand::SetHeading(None), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleBulletList, _window, cx| {
                this.dispatch_command(RichCommand::ToggleList(ListKind::Bullet), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleOrderedList, _window, cx| {
                this.dispatch_command(
                    RichCommand::ToggleList(ListKind::Ordered(NumberStyle::Decimal)),
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &ToggleChecklist, _window, cx| {
                this.dispatch_command(RichCommand::ToggleList(ListKind::Checklist), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleBlockquote, _window, cx| {
                this.dispatch_command(RichCommand::ToggleBlockquote, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCodeBlock, _window, cx| {
                this.dispatch_command(RichCommand::ToggleCodeBlock, cx);
            }))
            .on_action(cx.listener(|this, _: &InsertHorizontalRule, _window, cx| {
                this.dispatch_command(RichCommand::InsertHorizontalRule, cx);
            }))
            .on_action(cx.listener(|this, _: &AlignLeft, _window, cx| {
                this.dispatch_command(RichCommand::SetTextAlign(TextAlign::Left), cx);
            }))
            .on_action(cx.listener(|this, _: &AlignCenter, _window, cx| {
                this.dispatch_command(RichCommand::SetTextAlign(TextAlign::Center), cx);
            }))
            .on_action(cx.listener(|this, _: &AlignRight, _window, cx| {
                this.dispatch_command(RichCommand::SetTextAlign(TextAlign::Right), cx);
            }))
            .on_action(cx.listener(|this, _: &AlignJustify, _window, cx| {
                this.dispatch_command(RichCommand::SetTextAlign(TextAlign::Justify), cx);
            }))
            .on_action(cx.listener(|this, _: &ClearFormatting, _window, cx| {
                this.dispatch_command(RichCommand::ClearFormatting, cx);
            }))
            .on_action(cx.listener(|this, _: &IncreaseFontSize, _window, cx| {
                this.dispatch_command(RichCommand::AdjustFontSize(1.0), cx);
            }))
            .on_action(cx.listener(|this, _: &DecreaseFontSize, _window, cx| {
                this.dispatch_command(RichCommand::AdjustFontSize(-1.0), cx);
            }))
            .on_action(cx.listener(|this, _: &InsertTableRowAbove, _window, cx| {
                this.dispatch_command(RichCommand::InsertTableRow { after: false }, cx);
            }))
            .on_action(cx.listener(|this, _: &InsertTableRowBelow, _window, cx| {
                this.dispatch_command(RichCommand::InsertTableRow { after: true }, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteTableRow, _window, cx| {
                this.dispatch_command(RichCommand::DeleteTableRow, cx);
            }))
            .on_action(
                cx.listener(|this, _: &InsertTableColumnBefore, _window, cx| {
                    this.dispatch_command(RichCommand::InsertTableColumn { after: false }, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &InsertTableColumnAfter, _window, cx| {
                    this.dispatch_command(RichCommand::InsertTableColumn { after: true }, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &DeleteTableColumn, _window, cx| {
                this.dispatch_command(RichCommand::DeleteTableColumn, cx);
            }))
            .on_action(cx.listener(|this, _: &MergeTableCells, _window, cx| {
                this.dispatch_command(RichCommand::MergeTableCells, cx);
            }))
            .on_action(cx.listener(|this, _: &SplitTableCell, _window, cx| {
                this.dispatch_command(RichCommand::SplitTableCell, cx);
            }))
            .on_action(cx.listener(|this, _: &TriggerCompletion, _window, cx| {
                this.trigger_completion(cx);
            }))
            .on_action(cx.listener(|this, _: &PageUp, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::PageUp, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.handle_page_scroll_action(true, cx);
            }))
            .on_action(cx.listener(|this, _: &PageDown, window, cx| {
                if this.route_overlay_key(OverlayKeyAction::PageDown, window, cx)
                    == OverlayKeyResult::Handled
                {
                    return;
                }
                this.handle_page_scroll_action(false, cx);
            }))
            .on_scroll(cx.listener(Self::handle_scroll_wheel))
            .on_pinch(cx.listener(Self::handle_pinch))
            .on_modifiers_changed(cx.listener(|this, _, _, cx| {
                if this.hovered_link && this.policy.editing.enabled {
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_context_menu))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::abort_canvas_selection))
            .on_drag_move(cx.listener(Self::handle_external_drag_move))
            .on_drop(cx.listener(Self::handle_external_drop))
            .child(RichDocumentElement::new(cx.entity()))
    }
}

/// Stylable GPUI wrapper around [`Entity<RichDocumentView>`] implementing [`Styled`],
/// [`Element`], [`IntoElement`], [`gpui_kit::base::Disableable`], and
/// [`gpui_kit::base::FocusableExt`].
///
/// Apply layout, border, corner radius, shadow, background, disabled state, and focus-ring styles
/// directly in GPUI `render()` trees without mutating [`RichDocumentView`].
pub struct RichEditor {
    view: Entity<RichDocumentView>,
    style: StyleRefinement,
    focus_style: Option<StyleRefinement>,
    disabled: bool,
    focus_ring_enabled: bool,
}

impl RichEditor {
    /// Wraps `view` in a stylable GPUI element container.
    pub fn new(view: &Entity<RichDocumentView>) -> Self {
        Self {
            view: view.clone(),
            style: StyleRefinement::default(),
            focus_style: None,
            disabled: false,
            focus_ring_enabled: true,
        }
    }

    /// Configures a [`StyleRefinement`] applied while the wrapped editor has keyboard focus and
    /// is enabled.
    pub fn focus_style(mut self, builder: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.focus_style = Some(builder(StyleRefinement::default()));
        self
    }

    /// Returns true when the editor wrapper is currently disabled.
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }
}

impl gpui_kit::base::Disableable for RichEditor {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl gpui_kit::base::FocusableExt for RichEditor {
    fn focus_ring(mut self, enabled: bool) -> Self {
        self.focus_ring_enabled = enabled;
        self
    }

    fn is_focus_ring_enabled(&self) -> bool {
        self.focus_ring_enabled
    }
}

impl Styled for RichEditor {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for RichEditor {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (is_focused, focus_ring_color) = {
            let view = self.view.read(cx);
            (
                view.focus_handle.is_focused(window),
                view.active_theme(cx).ui.focus_ring,
            )
        };
        let mut container = div().relative().size_full().overflow_hidden();
        container.style().refine(&self.style);
        if self.disabled {
            container = container.opacity(0.6).cursor_default();
        } else if is_focused && let Some(focus_refinement) = &self.focus_style {
            container.style().refine(focus_refinement);
        }
        let ring_radii = container.style().corner_radii.clone();
        let mut container = container.child(self.view.clone());
        if !self.disabled && is_focused && self.focus_ring_enabled {
            let mut ring = div()
                .absolute()
                .inset_0()
                .border_2()
                .border_color(focus_ring_color);
            ring.style().corner_radii = ring_radii;
            container = container.child(ring);
        }
        if self.disabled {
            container = container.child(
                div()
                    .absolute()
                    .inset_0()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation()),
            );
        }
        let mut element = container.into_any_element();
        let layout_id = element.request_layout(window, cx);
        (layout_id, element)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}
