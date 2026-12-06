//! GPUI rendering and interactive editing layer for non-paginated `gpui-rich` documents.
//!
//! Enabled by the default `gpui` feature (built on `gpui-kit 0.10` with `default-features = false`).
//!
//! # Key Components
//!
//! * **View and Framing ([`view`])**: [`view::RichDocumentView`] hosts the document, command
//!   dispatcher (`dispatch_command` and `dispatch_programmatic_command`), read-only queries
//!   (`query`), `EntityInputHandler` IME support, scrolling, anchored zoom, selection, clipboard,
//!   pointer drag reordering, and file drop targets. [`view::RichEditor`] wraps a view with
//!   `Styled`, `Disableable`, and `FocusableExt` framing. GPUI actions are scoped to
//!   [`view::RICH_DOCUMENT_KEY_CONTEXT`] (`"RichDocument"`) with opt-in
//!   [`view::register_default_keybindings`].
//! * **6-Layer Virtualized Canvas ([`element`])**: [`element::RichDocumentElement`] paints visible
//!   blocks in strict z-order:
//!   - Layer 0: Canvas backdrop and infinite-length paper sheet (transparent alpha skips fills so
//!     [`view::RichEditor`] framing shows through).
//!   - Layer 1: Block chrome (table fills/borders, blockquote accent bars, code frames and headers,
//!     rules, list gutters, heading collapse chevrons).
//!   - Layer 2: Selection rectangles, `TableCells` grid highlights, and Layer 2 inline/block
//!     decorations.
//!   - Layer 3: Inline text highlights and rounded inline code pills.
//!   - Layer 4: Foreground glyphs, color emoji, underlines, strikethroughs, smart chips, decoded
//!     images and resize handles, footnote refs, hosted custom renderers, and optional debug
//!     overlays.
//!   - Layer 5: Active caret, ghost text, collaborator carets, reorder/drop guides, and scrollbars.
//!   - Deferred draw pass: Layer A anchored overlays ([`overlay`]) and Layer B completion menus
//!     ([`completion`]) painted outside the document clip mask.
//! * **Shaping and Assets ([`shaper`], [`asset`])**: [`shaper::GpuiShaper`] wraps GPUI's
//!   `WindowTextSystem` with cached font resolution and inline object measurement.
//!   [`asset::AssetProvider`] (`MemoryAssetProvider`, `FileAssetProvider`) resolves linked images
//!   while bundled `data:image/...` URIs decode locally.
//! * **Theming ([`theme`])**: [`theme::RichTheme`] separates visual tokens across `canvas`,
//!   `paper`, `blocks`, `ui`, `scrollbar`, and `debug`, supports `gpui_kit::base::Theme`
//!   synchronization, and stores typed per-extension themes via
//!   [`theme::RichTheme::extension_theme`].
//! * **Extensibility and Built-In Plugins ([`extension`], [`extensions`], [`overlay`],
//!   [`completion`])**: [`extension::ExtensionRegistry`] and [`extension::ExtensionPlugin`]
//!   connect custom block/inline renderers, typed commands, queries, and middleware. Built-in
//!   plugins live under [`extensions`] ([`extensions::emoji::EmojiExtension`],
//!   [`extensions::mermaid::MermaidExtension`], and [`extensions::equation::EquationExtension`]).

// Ensure `gpui-rich`'s `gpui-fast` feature stays synchronized with `gpui-kit`'s resolved backend.
const _: () = assert!(
    cfg!(feature = "gpui-fast") == gpui_kit::GPUI_FAST,
    "gpui-kit has the `gpui-fast` feature enabled, so `gpui-rich/gpui-fast` must also be enabled"
);

pub mod asset;
pub mod completion;
pub mod element;
pub mod extension;
pub mod extensions;
pub mod overlay;
pub mod shaper;
pub mod theme;
pub mod view;
