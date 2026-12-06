//! Curated everyday imports for host applications using `gpui-rich`.
//!
//! For full module discovery, import types from their canonical submodule paths under
//! [`crate::model`], [`crate::layout`], and (with the `gpui` feature) [`crate::gpui`].

pub use crate::model::block::{BlockId, BlockKind, BlockNode, Document};
pub use crate::model::codec::{CodecRegistry, DocumentCodec, HtmlCodec, JsonCodec, MarkdownCodec};
pub use crate::model::command::{CommandOutcome, InteractionPolicy, RichCommand};
pub use crate::model::inline::{InlineContent, InlineObject};
pub use crate::model::query::ModelQuery;
pub use crate::model::selection::{Affinity, DocPos, DocumentSelection};
pub use crate::model::style::{BlockStyle, HorizontalLayout, InlineStyle, StyleSheet};

#[cfg(feature = "gpui")]
#[cfg_attr(docsrs, doc(cfg(feature = "gpui")))]
pub use crate::gpui::extension::ExtensionPlugin;
#[cfg(feature = "gpui")]
#[cfg_attr(docsrs, doc(cfg(feature = "gpui")))]
pub use crate::gpui::theme::RichTheme;
#[cfg(feature = "gpui")]
#[cfg_attr(docsrs, doc(cfg(feature = "gpui")))]
pub use crate::gpui::view::{
    ConfigChange, RichDocumentEvent, RichDocumentView, RichEditor, ThemeSource, ViewConfig,
    ViewConfigPatch, ViewQuery, register_default_keybindings,
};
