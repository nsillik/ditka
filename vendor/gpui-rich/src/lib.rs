//! Non-paginated rich text document model, layout engine, and GPUI editor/renderer.
//!
//! `gpui-rich` is organized as three strict architectural layers in one crate:
//!
//! * [`model`]: Pure-Rust document tree, normalized inline spans, addressing, selections,
//!   transactions, undo/redo history, commands, queries, clipboard/HTML/Markdown/JSON codecs,
//!   durable anchors, source-backed editing, and optional CRDT synchronization.
//! * [`layout`]: Pure-Rust text shaping abstractions, Unicode BiDi and UAX #14 line composition,
//!   incremental block layout caching, Fenwick-tree virtualization, and continuous flow layout.
//! * `gpui` (enabled by the default `gpui` feature): `gpui-kit` rendering and interactive editing
//!   layer providing a 6-layer virtualized canvas, IME input, theming, anchored overlays,
//!   caret completion menus, and built-in extensions.
//!
//! Both [`model`] and [`layout`] have zero GPUI dependencies so headless tests, server-side
//! document processing, and codecs build with `--no-default-features`.
//!
//! # Quick Start (Headless Model and Layout)
//!
//! ```rust
//! use gpui_rich::layout::flow::FlowLayout;
//! use gpui_rich::layout::shaper::{MockBackend, MockShaper};
//! use gpui_rich::prelude::*;
//!
//! let mut document = Document::new();
//! document.add_paragraph(
//!     InlineContent::plain("Hello, gpui-rich!"),
//!     BlockStyle::default(),
//! );
//!
//! let mut flow = FlowLayout::<MockBackend>::default();
//! let mut shaper = MockShaper::default();
//! let visible = flow.layout_visible_blocks(&document, 0.0, 800.0, 600.0, 100.0, 1.0, &mut shaper);
//!
//! assert_eq!(visible.len(), 1);
//! assert!(flow.total_height() > 0.0);
//! ```
//!
//! # Architecture Overview
//!
//! ## Core Design
//!
//! * **Horizontal Canvas Modes**: [`model::style::HorizontalLayout::Fill`] reflows edge-to-edge across
//!   the viewport, while [`model::style::HorizontalLayout::Paper`] centers a continuous infinite-length
//!   paper sheet of fixed typographic width on a desk backdrop with horizontal scrolling when
//!   narrower or zoomed in.
//! * **Document Model**: Hierarchical [`model::block::BlockNode`] trees with monotonic
//!   [`model::block::BlockId`] and `version` counters, four structural shapes in
//!   [`model::block::BlockKind`] (`Text`, `Container`, `Grid`, `Leaf`) paired with open semantic
//!   kind strings and typed [`model::payload::CustomPayload`] storage, normalized contiguous
//!   [`model::inline::StyleSpan`] runs, `\u{FFFC}` inline object sentinels,
//!   [`model::selection::DocPos`] + [`model::selection::Affinity`] addressing,
//!   [`model::selection::DocumentSelection`] (`Text` and `TableCells`), and reversible
//!   [`model::transaction::Transaction`] / [`model::transaction::Step`] mutations with coalesced
//!   [`model::transaction::History`].
//! * **Command and Query Pipeline**: All interactive and programmatic mutations flow through
//!   [`model::command::RichCommand`] with [`model::command::CommandMiddleware`],
//!   [`model::command::InteractionPolicy`], and typed read-only queries
//!   ([`model::query::ModelQuery`] and `gpui::view::ViewQuery`).
//! * **Text Shaping and Line Composition**: Generic over [`layout::shaper::GlyphBackend`] and
//!   [`layout::shaper::TextShaper`] (`gpui::shaper::GpuiShaper` on GPU,
//!   [`layout::shaper::MockShaper`] in headless tests). Supports full Unicode BiDi (UAX #9 L1/L2
//!   reordering), UAX #14 line wrapping, UAX #29 emergency grapheme breaking, glyph cluster slicing,
//!   mixed-baseline line composition, tab stops, alignment and justification, and Linux COLRv1 emoji
//!   rasterization.
//! * **Virtualization and Scroll Anchoring**: Incremental [`layout::block::LayoutCache`] keyed by
//!   `(BlockId, version, width, zoom)`, Fenwick-tree [`layout::flow::HeightIndex`] (`O(log N)`
//!   prefix sums and `index_at_y` lookup), margin collapsing, per-view collapsible headings,
//!   `(BlockId, local_y_offset)` scroll anchoring ([`layout::flow::ScrollAnchor`]), and view-only
//!   [`model::style::StyleSheet`] overlays plus [`layout::block::BlockChromeMetrics`].
//!
//! ## Host Application Boundary
//!
//! `gpui-rich` owns document state transitions, layout, rendering, IME preedit, and GPUI actions
//! scoped to the `"RichDocument"` key context. Consuming host applications own outer chrome
//! (toolbars, menus, find bar UI, outline sidebars, command palettes), keymap customization,
//! asset fetching via `gpui::asset::AssetProvider`, and file workflows.
//!
//! Policy gating via [`model::command::InteractionPolicy`] controls user interactions independently
//! of rendering and codecs. Programmatic dispatch bypasses user policy for trusted host
//! operations, while user-initiated dispatch honors active reading and editing policy flags.
//!
//! ## Extensibility Seams
//!
//! 1. **Theming and Host Events**: `gpui::theme::RichTheme` organizes visual tokens across
//!    `canvas`, `paper`, `blocks`, `ui`, `scrollbar`, and `debug`, with typed per-extension theme
//!    storage and `gpui-kit` theme synchronization. `gpui::view::RichDocumentEvent` reports link
//!    activations, smart chip interactions, clipboard events, selection changes, mutations, source
//!    edits, hover targets, and viewport changes.
//! 2. **Ephemeral Decorations**: [`model::decoration::DecorationProvider`] emits transient block,
//!    inline, and overlay decorations through a checked [`model::decoration::DecorationWriter`]
//!    without mutating [`model::block::Document`] or [`model::transaction::History`].
//! 3. **Spec-Bound Extensions, Queries, and Middleware**: [`model::block::BlockSpec`] and
//!    [`model::inline::InlineSpec`] bind typed payloads to custom renderers
//!    (`gpui::extension::BlockRenderer`, `gpui::extension::InlineRenderer`), typed
//!    [`model::command::ExtensionCommand`] handlers with sealed [`model::command::ReadOnly`] or
//!    [`model::command::Edit`] effects, typed [`model::query::ExtensionQuery`] handlers, and
//!    [`model::command::CommandMiddleware`] hooks.
//! 4. **Anchored Overlays and Caret Completion**: Layer A (`gpui::overlay`) resolves caret,
//!    selection, inline-object, block, and table anchors with flip and viewport clamping. Layer B
//!    (`gpui::completion`) builds multi-provider prefix, word-prefix, and manual completion menus
//!    on top of Layer A.
//!
//! # Feature Flags
//!
//! | Feature | Default | Description |
//! | :--- | :---: | :--- |
//! | `gpui` | Yes | Enables the `gpui` rendering, view, input, theming, overlay, completion, and emoji modules via `gpui-kit`. |
//! | `gpui-fast` | No | Enables `gpui` and forwards `gpui-kit/gpui-fast` with a compile-time backend synchronization check. |
//! | `mermaid` | No | Enables `model::extensions::mermaid::BuiltInMermaidBackend` (`merman`) for pure-Rust Mermaid SVG compilation. |
//! | `equation` | No | Enables `model::extensions::equation::BuiltInEquationBackend` (`ratex-*`) for pure-Rust LaTeX equation layout and SVG rendering. |

#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(rustdoc::broken_intra_doc_links, rustdoc::private_intra_doc_links)]

#[cfg(feature = "gpui")]
#[cfg_attr(docsrs, doc(cfg(feature = "gpui")))]
pub use gpui_kit;

#[cfg(feature = "gpui")]
#[cfg_attr(docsrs, doc(cfg(feature = "gpui")))]
pub mod gpui;
pub mod layout;
pub mod model;
pub mod prelude;
