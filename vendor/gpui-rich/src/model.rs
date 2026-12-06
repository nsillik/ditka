//! Pure-Rust document model, transactions, commands, queries, clipboard, and codecs.
//!
//! This module has zero GPUI dependencies and compiles under `--no-default-features`.
//!
//! # Core Building Blocks
//!
//! * **Document Tree ([`block`], [`inline`], [`style`], [`payload`])**: [`block::Document`] holds
//!   a tree of [`block::BlockNode`] values identified by monotonic [`block::BlockId`]s and
//!   `version` counters. Each block has one of four structural shapes in [`block::BlockKind`]
//!   (`Text`, `Container`, `Grid`, `Leaf`) paired with a semantic kind string and optional
//!   [`payload::CustomPayload`]. Text blocks store [`inline::InlineContent`] with normalized
//!   contiguous [`inline::StyleSpan`] runs and `\u{FFFC}` inline object sentinels
//!   ([`inline::InlineObject`]).
//! * **Addressing and Selection ([`selection`], [`navigation`], [`anchors`])**:
//!   [`selection::DocPos`] and [`selection::Affinity`] address UTF-8 offsets within leaf text
//!   blocks; [`selection::DocumentSelection`] represents either a linear text range or a
//!   rectangular `TableCells` selection. [`anchors::AnchorStore`] tracks durable bookmarks and
//!   pageless footnote bodies through edits.
//! * **Mutations and Undo/Redo ([`transaction`], [`edit`], [`command`])**: All document mutations
//!   compile to reversible [`transaction::Step`]s inside a [`transaction::Transaction`] and record
//!   coalesced [`transaction::History`] entries. [`command::RichCommand`] unifies viewer
//!   navigation, formatting, structural edits, table grid operations, and typed
//!   [`command::ExtensionCommand`]s behind [`command::InteractionPolicy`] and
//!   [`command::CommandMiddleware`].
//! * **Queries and Decorations ([`query`], [`decoration`])**: [`query::ModelQuery`] provides
//!   read-only inspections and codec exports. [`decoration::DecorationProvider`] produces
//!   ephemeral layout/paint overlays without mutating [`block::Document`] or
//!   [`transaction::History`].
//! * **Serialization, Source Buffers, and Sync ([`codec`], [`clipboard`], [`source`], [`sync`])**:
//!   [`codec::CodecRegistry`] dispatches built-in [`codec::MarkdownCodec`], [`codec::HtmlCodec`],
//!   and [`codec::JsonCodec`] conversions. [`clipboard::ClipboardFragment`] preserves rich spans,
//!   containers, and tables across HTML/plain-text copy and paste. [`source::SourceBuffer`] and
//!   [`source::SourcePresentation`] power exact UTF-8 source-backed editing.
//!   [`sync::CrdtSyncBridge`] attaches an optional LWW-Element-Set CRDT over
//!   [`command::CommandMiddleware::after_transaction`].
//! * **Components and Built-In Extensions ([`components`], [`extensions`])**: Document-owned
//!   dropdowns, variables, and building blocks, plus pure-Rust specs, commands, and optional
//!   compilers for Mermaid diagrams (`mermaid` feature) and LaTeX equations (`equation` feature).

pub mod anchors;
pub mod block;
pub mod clipboard;
pub mod codec;
pub mod command;
pub mod components;
pub mod decoration;
pub mod edit;
pub mod extensions;
pub mod inline;
pub mod navigation;
pub mod payload;
pub mod query;
pub mod selection;
pub mod source;
pub mod style;
pub mod sync;
pub mod transaction;
