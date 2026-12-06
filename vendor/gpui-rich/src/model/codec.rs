//! Pluggable [`DocumentCodec`] abstraction with format-typed direct calls, dynamic
//! [`CodecRegistry`] dispatch, and built-in Markdown (GFM), HTML, and JSON codecs.
//!
//! Direct Rust codec calls tie [`EncodedDocument<Format>`] to a codec's associated [`DocumentCodec::Format`]
//! so encoded text from one codec cannot be passed to another by mistake:
//!
//! ```rust
//! use gpui_rich::prelude::*;
//!
//! let mut doc = Document::new();
//! doc.add_paragraph(InlineContent::plain("Hello"), Default::default());
//! let encoded_md = MarkdownCodec.encode(&doc).unwrap();
//! let roundtrip = MarkdownCodec.decode(&encoded_md).unwrap();
//! assert_eq!(roundtrip.blocks().len(), 1);
//!
//! let encoded_html = HtmlCodec::default().encode(&doc).unwrap();
//! let _ = HtmlCodec::default().decode(&encoded_html).unwrap();
//! ```
//!
//! Mixing encoded formats fails at compile time:
//! ```compile_fail
//! use gpui_rich::prelude::*;
//!
//! let doc = Document::new();
//! let encoded_md = MarkdownCodec.encode(&doc).unwrap();
//! let _ = HtmlCodec::default().decode(&encoded_md);
//! ```

use crate::model::block::{
    BlockId, BlockKind, BlockNode, ColumnSpec, Document, ListId, ListKind, NumberStyle, TableBlock,
    TableBorderStyle, TableCell, TableRow, block_kinds,
};
use crate::model::clipboard::ClipboardFragment;
use crate::model::command::RichCommand;
use crate::model::extensions::equation::{
    EQUATION_BLOCK_KIND, EquationBlockData, EquationBlockSpec, INLINE_EQUATION_KIND,
    InlineEquationData, InlineEquationSpec,
};
use crate::model::extensions::mermaid::{MERMAID_KIND, MermaidData, MermaidSpec};
use crate::model::inline::{
    ChipKind, ImageAssetId, InlineContent, InlineObject, InlineVAlign, OBJECT_REPLACEMENT_CHAR,
    StyleSpan,
};
use crate::model::payload::CustomPayload;
use crate::model::source::{
    MarkdownSourcePresentation, SourceBlockInteraction, SourceBlockMapping,
    SourceBlockPresentation, SourceBuffer, SourceChange, SourceEdit, SourceInlinePresentation,
    SourceLinePresentation, SourceRichPresentation, SourceTableCellMap, SourceTextMap,
};
use crate::model::style::{
    BaselineShift, BlockStyle, FontWeight, InlineStyle, StyleId, TextAlign, UnderlineKind,
};
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

/// Format marker for [`JsonCodec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JsonFormat;

/// Format marker for [`HtmlCodec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HtmlFormat;

/// Format marker for [`MarkdownCodec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MarkdownFormat;

/// Encoded document text tagged with its concrete codec `Format` marker.
///
/// Direct calls to [`DocumentCodec::encode`] return `EncodedDocument<Self::Format>`, preventing
/// callers from passing one codec's output to another codec's [`DocumentCodec::decode`].
/// Constructing an [`EncodedDocument`] from untrusted input via [`Self::from_raw`] is explicit
/// and still validated by [`DocumentCodec::decode`].
pub struct EncodedDocument<Format> {
    text: String,
    _format: PhantomData<fn() -> Format>,
}

impl<Format> EncodedDocument<Format> {
    /// Tags raw untrusted text as a candidate for `Format`. Validation happens in [`DocumentCodec::decode`].
    pub fn from_raw(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            _format: PhantomData,
        }
    }

    /// Borrows the encoded string content.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Unwraps the inner encoded string.
    pub fn into_string(self) -> String {
        self.text
    }
}

impl<Format> Clone for EncodedDocument<Format> {
    fn clone(&self) -> Self {
        Self {
            text: self.text.clone(),
            _format: PhantomData,
        }
    }
}

impl<Format> fmt::Debug for EncodedDocument<Format> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EncodedDocument")
            .field("text", &self.text)
            .finish()
    }
}

impl<Format> PartialEq for EncodedDocument<Format> {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl<Format> Eq for EncodedDocument<Format> {}

/// Stable codec format identifier such as `"markdown"`, `"html"`, or `"json"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FormatId(String);

impl FormatId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for FormatId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for FormatId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for FormatId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// MIME media type lookup key such as `"text/markdown"` or `"text/html"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MimeType(String);

impl MimeType {
    pub fn new(mime: impl Into<String>) -> Self {
        Self(mime.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for MimeType {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for MimeType {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for MimeType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// File suffix lookup key such as `"md"` or `"html"` (leading dots are normalized away).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileExtension(String);

impl FileExtension {
    pub fn new(extension: impl Into<String>) -> Self {
        let raw = extension.into();
        let trimmed = raw.trim_start_matches('.').to_owned();
        Self(trimmed)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for FileExtension {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for FileExtension {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl fmt::Display for FileExtension {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Structured error returned by [`DocumentCodec`] and [`CodecRegistry`] operations.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodecError {
    /// Attempted to register a codec with a `format_id` already present in the registry.
    DuplicateFormatId { format_id: FormatId },
    /// No codec was registered for `format_id`.
    UnknownFormatId { format_id: FormatId },
    /// No codec claimed `mime_type`.
    UnknownMimeType { mime_type: MimeType },
    /// No codec claimed `extension`.
    UnknownFileExtension { extension: FileExtension },
    /// Multiple registered codecs claimed `mime_type`; select explicitly by [`FormatId`].
    AmbiguousMimeType {
        mime_type: MimeType,
        candidates: Vec<FormatId>,
    },
    /// Multiple registered codecs claimed `extension`; select explicitly by [`FormatId`].
    AmbiguousFileExtension {
        extension: FileExtension,
        candidates: Vec<FormatId>,
    },
    /// Input could not be parsed by the codec.
    Parse {
        format_id: FormatId,
        message: String,
    },
    /// Document could not be serialized by the codec.
    Serialize {
        format_id: FormatId,
        message: String,
    },
}

impl CodecError {
    /// Constructs a parse error for `format_id`.
    pub fn parse(format_id: impl Into<FormatId>, message: impl Into<String>) -> Self {
        Self::Parse {
            format_id: format_id.into(),
            message: message.into(),
        }
    }

    /// Constructs a serialization error for `format_id`.
    pub fn serialize(format_id: impl Into<FormatId>, message: impl Into<String>) -> Self {
        Self::Serialize {
            format_id: format_id.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateFormatId { format_id } => {
                write!(
                    formatter,
                    "duplicate document codec format ID '{format_id}'"
                )
            }
            Self::UnknownFormatId { format_id } => {
                write!(formatter, "unknown document codec format ID '{format_id}'")
            }
            Self::UnknownMimeType { mime_type } => {
                write!(
                    formatter,
                    "no document codec registered for MIME type '{mime_type}'"
                )
            }
            Self::UnknownFileExtension { extension } => {
                write!(
                    formatter,
                    "no document codec registered for file extension '{extension}'"
                )
            }
            Self::AmbiguousMimeType {
                mime_type,
                candidates,
            } => write!(
                formatter,
                "ambiguous MIME type '{mime_type}' matched multiple codecs: {}",
                candidates
                    .iter()
                    .map(FormatId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::AmbiguousFileExtension {
                extension,
                candidates,
            } => write!(
                formatter,
                "ambiguous file extension '{extension}' matched multiple codecs: {}",
                candidates
                    .iter()
                    .map(FormatId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Parse { format_id, message } => {
                write!(
                    formatter,
                    "codec '{format_id}' failed to parse input: {message}"
                )
            }
            Self::Serialize { format_id, message } => {
                write!(
                    formatter,
                    "codec '{format_id}' failed to serialize document: {message}"
                )
            }
        }
    }
}

impl std::error::Error for CodecError {}

/// Pluggable document serializer and deserializer bound to an associated [`Self::Format`] marker.
pub trait DocumentCodec {
    /// Marker type distinguishing this codec's [`EncodedDocument`] from other formats at compile time.
    type Format: 'static;

    /// Stable short identifier such as `"markdown"`, `"html"`, or `"json"`.
    fn format_id(&self) -> &str;

    /// Supported MIME types such as `["text/markdown"]`.
    fn mime_types(&self) -> &[&str];

    /// Supported file extensions (without leading dot) such as `["md", "markdown"]`.
    fn file_extensions(&self) -> &[&str];

    /// Serializes `document` into a format-tagged [`EncodedDocument`].
    fn encode(&self, document: &Document) -> Result<EncodedDocument<Self::Format>, CodecError>;

    /// Parses a format-tagged [`EncodedDocument`] into a fresh [`Document`].
    fn decode(&self, input: &EncodedDocument<Self::Format>) -> Result<Document, CodecError>;

    /// Explicit fallible decode from untrusted raw text (for example from disk or network).
    fn decode_raw(&self, input: &str) -> Result<Document, CodecError> {
        let candidate = EncodedDocument::<Self::Format>::from_raw(input);
        self.decode(&candidate)
    }
}

/// Format-erased dynamic codec interface exposed only inside [`CodecRegistry`] lookup.
pub trait DynamicDocumentCodec {
    /// Stable short identifier such as `"markdown"`, `"html"`, or `"json"`.
    fn format_id(&self) -> &str;

    /// Supported MIME types such as `["text/markdown"]`.
    fn mime_types(&self) -> &[&str];

    /// Supported file extensions (without leading dot) such as `["md", "markdown"]`.
    fn file_extensions(&self) -> &[&str];

    /// Serializes `document` into raw text.
    fn encode_raw(&self, document: &Document) -> Result<String, CodecError>;

    /// Parses untrusted raw text into a fresh [`Document`].
    fn decode_raw(&self, input: &str) -> Result<Document, CodecError>;
}

struct ErasedCodec<C>(C);

impl<C: DocumentCodec> DynamicDocumentCodec for ErasedCodec<C> {
    fn format_id(&self) -> &str {
        self.0.format_id()
    }

    fn mime_types(&self) -> &[&str] {
        self.0.mime_types()
    }

    fn file_extensions(&self) -> &[&str] {
        self.0.file_extensions()
    }

    fn encode_raw(&self, document: &Document) -> Result<String, CodecError> {
        self.0.encode(document).map(EncodedDocument::into_string)
    }

    fn decode_raw(&self, input: &str) -> Result<Document, CodecError> {
        self.0.decode_raw(input)
    }
}

/// Registry of pluggable [`DocumentCodec`] implementations indexed by [`FormatId`], [`MimeType`],
/// or [`FileExtension`].
#[derive(Default)]
pub struct CodecRegistry {
    codecs: Vec<Box<dyn DynamicDocumentCodec>>,
}

impl CodecRegistry {
    /// Creates an empty codec registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a registry pre-populated with [`MarkdownCodec`], [`HtmlCodec`], and [`JsonCodec`].
    pub fn with_builtin_codecs() -> Self {
        let mut registry = Self::new();
        for registration in [
            registry.register(MarkdownCodec),
            registry.register(HtmlCodec::default()),
            registry.register(JsonCodec),
        ] {
            if let Err(error) = registration {
                debug_assert!(false, "built-in codec registration failed: {error}");
            }
        }
        registry
    }

    /// Registers `codec`, rejecting duplicate format identifiers (case-insensitive).
    pub fn register<C: DocumentCodec + 'static>(&mut self, codec: C) -> Result<(), CodecError> {
        let format_id = codec.format_id();
        if self
            .codecs
            .iter()
            .any(|existing| existing.format_id().eq_ignore_ascii_case(format_id))
        {
            return Err(CodecError::DuplicateFormatId {
                format_id: FormatId::new(format_id),
            });
        }
        self.codecs.push(Box::new(ErasedCodec(codec)));
        Ok(())
    }

    /// Looks up a registered codec by its [`FormatId`] (case-insensitive).
    pub fn get(&self, format_id: &FormatId) -> Result<&dyn DynamicDocumentCodec, CodecError> {
        self.codecs
            .iter()
            .find(|codec| codec.format_id().eq_ignore_ascii_case(format_id.as_str()))
            .map(Box::as_ref)
            .ok_or_else(|| CodecError::UnknownFormatId {
                format_id: format_id.clone(),
            })
    }

    /// Looks up a registered codec matching `mime_type` (case-insensitive), reporting ambiguity
    /// when multiple codecs claim the same MIME type.
    pub fn get_by_mime(
        &self,
        mime_type: &MimeType,
    ) -> Result<&dyn DynamicDocumentCodec, CodecError> {
        let matches: Vec<&dyn DynamicDocumentCodec> = self
            .codecs
            .iter()
            .filter(|codec| {
                codec
                    .mime_types()
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(mime_type.as_str()))
            })
            .map(Box::as_ref)
            .collect();
        match matches.as_slice() {
            [] => Err(CodecError::UnknownMimeType {
                mime_type: mime_type.clone(),
            }),
            [single] => Ok(*single),
            many => Err(CodecError::AmbiguousMimeType {
                mime_type: mime_type.clone(),
                candidates: many
                    .iter()
                    .map(|codec| FormatId::new(codec.format_id()))
                    .collect(),
            }),
        }
    }

    /// Looks up a registered codec matching `extension`, reporting ambiguity when multiple codecs
    /// claim the same suffix.
    pub fn get_by_extension(
        &self,
        extension: &FileExtension,
    ) -> Result<&dyn DynamicDocumentCodec, CodecError> {
        let trimmed = extension.as_str().trim_start_matches('.');
        let matches: Vec<&dyn DynamicDocumentCodec> = self
            .codecs
            .iter()
            .filter(|codec| {
                codec
                    .file_extensions()
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(trimmed))
            })
            .map(Box::as_ref)
            .collect();
        match matches.as_slice() {
            [] => Err(CodecError::UnknownFileExtension {
                extension: extension.clone(),
            }),
            [single] => Ok(*single),
            many => Err(CodecError::AmbiguousFileExtension {
                extension: extension.clone(),
                candidates: many
                    .iter()
                    .map(|codec| FormatId::new(codec.format_id()))
                    .collect(),
            }),
        }
    }

    /// Encodes `document` using the codec registered for `format_id`.
    pub fn encode_as(
        &self,
        format_id: &FormatId,
        document: &Document,
    ) -> Result<String, CodecError> {
        let codec = self.get(format_id)?;
        codec.encode_raw(document)
    }

    /// Decodes raw `input` using the codec registered for `format_id`.
    pub fn decode_as(&self, format_id: &FormatId, input: &str) -> Result<Document, CodecError> {
        let codec = self.get(format_id)?;
        codec.decode_raw(input)
    }

    /// Decodes raw `input` using the unique codec matching `mime_type`.
    pub fn decode_by_mime(
        &self,
        mime_type: &MimeType,
        input: &str,
    ) -> Result<Document, CodecError> {
        let codec = self.get_by_mime(mime_type)?;
        codec.decode_raw(input)
    }

    /// Decodes raw `input` using the unique codec matching `extension`.
    pub fn decode_by_extension(
        &self,
        extension: &FileExtension,
        input: &str,
    ) -> Result<Document, CodecError> {
        let codec = self.get_by_extension(extension)?;
        codec.decode_raw(input)
    }
}

/// Current schema version written by [`JsonCodec::encode`].
pub const JSON_SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize)]
struct VersionedDocumentEnvelopeRef<'doc> {
    schema_version: u32,
    document: &'doc Document,
}

#[derive(serde::Deserialize)]
struct VersionedDocumentEnvelopeOwned {
    schema_version: u32,
    document: Document,
}

/// Built-in JSON [`DocumentCodec`] writing versioned envelopes (`schema_version`) and decoding
/// both versioned envelopes and raw [`Document`] JSON.
#[derive(Clone, Copy, Debug, Default)]
pub struct JsonCodec;

impl DocumentCodec for JsonCodec {
    type Format = JsonFormat;

    fn format_id(&self) -> &str {
        "json"
    }

    fn mime_types(&self) -> &[&str] {
        &["application/json"]
    }

    fn file_extensions(&self) -> &[&str] {
        &["json"]
    }

    fn encode(&self, document: &Document) -> Result<EncodedDocument<Self::Format>, CodecError> {
        let envelope = VersionedDocumentEnvelopeRef {
            schema_version: JSON_SCHEMA_VERSION,
            document,
        };
        let text = serde_json::to_string_pretty(&envelope)
            .map_err(|error| CodecError::serialize(self.format_id(), error.to_string()))?;
        Ok(EncodedDocument::from_raw(text))
    }

    fn decode(&self, input: &EncodedDocument<Self::Format>) -> Result<Document, CodecError> {
        let value: serde_json::Value = serde_json::from_str(input.as_str())
            .map_err(|error| CodecError::parse(self.format_id(), error.to_string()))?;
        if value
            .as_object()
            .is_some_and(|object| object.contains_key("schema_version"))
        {
            let envelope: VersionedDocumentEnvelopeOwned = serde_json::from_value(value)
                .map_err(|error| CodecError::parse(self.format_id(), error.to_string()))?;
            if envelope.schema_version == 0 || envelope.schema_version > JSON_SCHEMA_VERSION {
                return Err(CodecError::parse(
                    self.format_id(),
                    format!(
                        "unsupported JSON document schema_version {} (supported: 1..={JSON_SCHEMA_VERSION})",
                        envelope.schema_version
                    ),
                ));
            }
            Ok(envelope.document)
        } else {
            serde_json::from_value::<Document>(value)
                .map_err(|error| CodecError::parse(self.format_id(), error.to_string()))
        }
    }
}

/// Built-in HTML [`DocumentCodec`] built over normalized semantic HTML serialization and parsing.
#[derive(Clone, Copy, Debug, Default)]
pub struct HtmlCodec {
    /// When true, wraps encoded HTML in a minimal `<!DOCTYPE html><html><body>...</body></html>` envelope.
    pub full_document: bool,
}

impl HtmlCodec {
    pub const fn new(full_document: bool) -> Self {
        Self { full_document }
    }
}

impl DocumentCodec for HtmlCodec {
    type Format = HtmlFormat;

    fn format_id(&self) -> &str {
        "html"
    }

    fn mime_types(&self) -> &[&str] {
        &["text/html"]
    }

    fn file_extensions(&self) -> &[&str] {
        &["html", "htm"]
    }

    fn encode(&self, document: &Document) -> Result<EncodedDocument<Self::Format>, CodecError> {
        let body = ClipboardFragment::from_document(document).to_html();
        let text = if self.full_document {
            format!(
                "<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body>{body}</body></html>"
            )
        } else {
            body
        };
        Ok(EncodedDocument::from_raw(text))
    }

    fn decode(&self, input: &EncodedDocument<Self::Format>) -> Result<Document, CodecError> {
        let fragment = ClipboardFragment::from_html(input.as_str());
        let mut document = Document::new();
        for node in fragment.to_block_nodes(&mut document) {
            document.push_block(node);
        }
        Ok(document)
    }
}

/// Configuration options for [`ConfigurableMarkdownCodec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkdownCodecConfig {
    /// When `true` (default), ```` ```mermaid ```` fenced blocks decode into [`MermaidSpec`] leaf
    /// blocks and [`MermaidSpec`] blocks encode back to standard ```` ```mermaid ```` fences.
    pub mermaid_fences: bool,
    /// When `true` (default), `$$ ... $$` / ```` ```math ```` blocks and `$ ... $` inline spans
    /// round-trip with [`EquationBlockSpec`] and [`InlineEquationSpec`].
    pub math_expressions: bool,
}

impl Default for MarkdownCodecConfig {
    fn default() -> Self {
        Self {
            mermaid_fences: true,
            math_expressions: true,
        }
    }
}

/// Configurable GitHub-Flavored Markdown [`DocumentCodec`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConfigurableMarkdownCodec {
    pub config: MarkdownCodecConfig,
}

impl ConfigurableMarkdownCodec {
    /// Creates a Markdown codec with explicit `config`.
    pub const fn new(config: MarkdownCodecConfig) -> Self {
        Self { config }
    }
}

impl DocumentCodec for ConfigurableMarkdownCodec {
    type Format = MarkdownFormat;

    fn format_id(&self) -> &str {
        "markdown"
    }

    fn mime_types(&self) -> &[&str] {
        &["text/markdown", "text/x-markdown"]
    }

    fn file_extensions(&self) -> &[&str] {
        &["md", "markdown"]
    }

    fn encode(&self, document: &Document) -> Result<EncodedDocument<Self::Format>, CodecError> {
        let mut output = String::new();
        encode_markdown_blocks(&document.blocks, "", self.config, &mut output)?;
        Ok(EncodedDocument::from_raw(output))
    }

    fn decode(&self, input: &EncodedDocument<Self::Format>) -> Result<Document, CodecError> {
        let normalized = input.as_str().replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        let mut document = Document::new();
        let blocks = parse_markdown_blocks(&lines, self.config, &mut document);
        for block in blocks {
            document.push_block(block);
        }
        Ok(document)
    }
}

/// Built-in GitHub-Flavored Markdown [`DocumentCodec`].
#[derive(Clone, Copy, Debug, Default)]
pub struct MarkdownCodec;

impl MarkdownCodec {
    /// Returns a [`ConfigurableMarkdownCodec`] using `config`.
    pub const fn with_config(config: MarkdownCodecConfig) -> ConfigurableMarkdownCodec {
        ConfigurableMarkdownCodec::new(config)
    }
}

impl DocumentCodec for MarkdownCodec {
    type Format = MarkdownFormat;

    fn format_id(&self) -> &str {
        "markdown"
    }

    fn mime_types(&self) -> &[&str] {
        &["text/markdown", "text/x-markdown"]
    }

    fn file_extensions(&self) -> &[&str] {
        &["md", "markdown"]
    }

    fn encode(&self, document: &Document) -> Result<EncodedDocument<Self::Format>, CodecError> {
        ConfigurableMarkdownCodec::default().encode(document)
    }

    fn decode(&self, input: &EncodedDocument<Self::Format>) -> Result<Document, CodecError> {
        ConfigurableMarkdownCodec::default().decode(input)
    }
}

// ============================================================================
// Markdown Encoding
// ============================================================================

fn encode_markdown_blocks(
    blocks: &[BlockNode],
    line_prefix: &str,
    config: MarkdownCodecConfig,
    output: &mut String,
) -> Result<(), CodecError> {
    let mut ordered_counters: HashMap<(ListId, u8), usize> = HashMap::new();

    for (index, block) in blocks.iter().enumerate() {
        let is_list_item = block.kind.list_item_data().is_some();
        let prev_is_list_item = index
            .checked_sub(1)
            .and_then(|prev| blocks.get(prev))
            .is_some_and(|prev| prev.kind.list_item_data().is_some());

        if index > 0 {
            if is_list_item && prev_is_list_item {
                output.push('\n');
            } else {
                output.push('\n');
                if !line_prefix.is_empty() {
                    output.push_str(line_prefix.trim_end());
                }
                output.push('\n');
            }
        }

        match &block.kind {
            BlockKind::Text {
                kind,
                data,
                content,
            } => match kind.as_ref() {
                block_kinds::HEADING => {
                    let level = block.kind.heading_data().map(|h| h.level).unwrap_or(1);
                    output.push_str(line_prefix);
                    let clamped = level.clamp(1, 6) as usize;
                    for _ in 0..clamped {
                        output.push('#');
                    }
                    output.push(' ');
                    output.push_str(&encode_markdown_inline(content, config));
                }
                block_kinds::LIST_ITEM => {
                    if let Some(item) = block.kind.list_item_data() {
                        ordered_counters.retain(|&(id, level), _| {
                            id != item.list_id || level <= item.indent_level
                        });
                        output.push_str(line_prefix);
                        for _ in 0..(item.indent_level as usize) {
                            output.push_str("  ");
                        }
                        match item.kind {
                            ListKind::Bullet => output.push_str("- "),
                            ListKind::Checklist => {
                                if item.checked.unwrap_or(false) {
                                    output.push_str("- [x] ");
                                } else {
                                    output.push_str("- [ ] ");
                                }
                            }
                            ListKind::Ordered(_) => {
                                let counter = ordered_counters
                                    .entry((item.list_id, item.indent_level))
                                    .or_insert(0);
                                *counter += 1;
                                output.push_str(&format!("{counter}. "));
                            }
                        }
                        output.push_str(&encode_markdown_inline(content, config));
                    }
                }
                block_kinds::CODE_BLOCK => {
                    output.push_str(line_prefix);
                    output.push_str("```");
                    if let Some(code) = block.kind.code_block_data()
                        && let Some(lang) = &code.language
                    {
                        output.push_str(lang);
                    }
                    output.push('\n');
                    for line in content.text.split('\n') {
                        output.push_str(line_prefix);
                        output.push_str(line);
                        output.push('\n');
                    }
                    output.push_str(line_prefix);
                    output.push_str("```");
                }
                block_kinds::PARAGRAPH => {
                    let rendered = encode_markdown_inline(content, config);
                    for (line_idx, line) in rendered.split('\n').enumerate() {
                        if line_idx > 0 {
                            output.push_str("  \n");
                        }
                        output.push_str(line_prefix);
                        output.push_str(line);
                    }
                }
                _ => {
                    output.push_str(line_prefix);
                    let payload = serde_json::to_string(data)
                        .map_err(|error| CodecError::serialize("markdown", error.to_string()))?;
                    output.push_str(&format!("<!-- gpui-rich:{kind} {payload} -->\n"));
                    let rendered = encode_markdown_inline(content, config);
                    for (line_idx, line) in rendered.split('\n').enumerate() {
                        if line_idx > 0 {
                            output.push_str("  \n");
                        }
                        output.push_str(line_prefix);
                        output.push_str(line);
                    }
                }
            },
            BlockKind::Container {
                kind,
                data,
                children,
                ..
            } => {
                if kind.as_ref() == block_kinds::BLOCKQUOTE {
                    let nested_prefix = format!("{line_prefix}> ");
                    encode_markdown_blocks(children, &nested_prefix, config, output)?;
                } else {
                    output.push_str(line_prefix);
                    let payload = serde_json::to_string(data)
                        .map_err(|error| CodecError::serialize("markdown", error.to_string()))?;
                    output.push_str(&format!("<!-- gpui-rich:{kind} {payload} -->\n"));
                    let nested_prefix = format!("{line_prefix}> ");
                    encode_markdown_blocks(children, &nested_prefix, config, output)?;
                }
            }
            BlockKind::Grid { table, .. } => {
                encode_markdown_table(table, line_prefix, config, output);
            }
            BlockKind::Leaf { kind, data } => {
                if kind.as_ref() == block_kinds::HORIZONTAL_RULE {
                    output.push_str(line_prefix);
                    output.push_str("---");
                } else if config.mermaid_fences
                    && kind.as_ref() == MERMAID_KIND
                    && let Ok(mermaid) = data.try_as_typed::<MermaidData>()
                {
                    output.push_str(line_prefix);
                    output.push_str("```mermaid\n");
                    for line in mermaid.source.split('\n') {
                        output.push_str(line_prefix);
                        output.push_str(line);
                        output.push('\n');
                    }
                    output.push_str(line_prefix);
                    output.push_str("```");
                } else if config.math_expressions
                    && kind.as_ref() == EQUATION_BLOCK_KIND
                    && let Ok(equation) = data.try_as_typed::<EquationBlockData>()
                {
                    output.push_str(line_prefix);
                    output.push_str("$$\n");
                    for line in equation.source.split('\n') {
                        output.push_str(line_prefix);
                        output.push_str(line);
                        output.push('\n');
                    }
                    output.push_str(line_prefix);
                    output.push_str("$$");
                } else {
                    output.push_str(line_prefix);
                    let payload = serde_json::to_string(data)
                        .map_err(|error| CodecError::serialize("markdown", error.to_string()))?;
                    output.push_str(&format!("<!-- gpui-rich:{kind} {payload} -->"));
                }
            }
        }
    }
    Ok(())
}

fn encode_markdown_table(
    table: &TableBlock,
    line_prefix: &str,
    config: MarkdownCodecConfig,
    output: &mut String,
) {
    if table.rows.is_empty() {
        return;
    }
    let col_count = table.grid_col_count();
    let (_, placements, occupancy) = table.resolve_grid();

    let render_row = |row_idx: usize| -> Vec<(String, TextAlign)> {
        let mut cells = Vec::with_capacity(col_count);
        for col in 0..col_count {
            let text_and_align = occupancy
                .get(row_idx)
                .and_then(|row_slots| row_slots.get(col))
                .and_then(|slot| *slot)
                .and_then(|placement_idx| placements.get(placement_idx))
                .and_then(|placement| {
                    if placement.row_index != row_idx || placement.visual_col != col {
                        return None;
                    }
                    let cell = table
                        .rows
                        .get(placement.row_index)?
                        .cells
                        .get(placement.cell_index)?;
                    let align = cell
                        .blocks
                        .first()
                        .map(|block| block.style.align)
                        .unwrap_or(TextAlign::Left);
                    let joined: Vec<String> = cell
                        .blocks
                        .iter()
                        .filter_map(|block| block.kind.inline_content())
                        .map(|inline| encode_markdown_inline(inline, config))
                        .collect();
                    Some((joined.join("<br>").replace('|', "\\|"), align))
                })
                .unwrap_or_else(|| (String::new(), TextAlign::Left));
            cells.push(text_and_align);
        }
        cells
    };

    for row_idx in 0..table.rows.len() {
        if row_idx > 0 {
            output.push('\n');
        }
        let cells = render_row(row_idx);
        output.push_str(line_prefix);
        output.push('|');
        for (cell_text, _) in &cells {
            output.push(' ');
            output.push_str(cell_text);
            output.push_str(" |");
        }
        if row_idx == 0 {
            output.push('\n');
            output.push_str(line_prefix);
            output.push('|');
            for (_, align) in &cells {
                let separator = match align {
                    TextAlign::Center => " :---: |",
                    TextAlign::Right => " ---: |",
                    TextAlign::Left | TextAlign::Justify => " --- |",
                };
                output.push_str(separator);
            }
        }
    }
}

fn encode_markdown_inline(content: &InlineContent, config: MarkdownCodecConfig) -> String {
    if content.is_empty() {
        return String::new();
    }
    let mut output = String::with_capacity(content.text.len());
    for span in &content.spans {
        let Some(slice) = content.text.get(span.range.clone()) else {
            continue;
        };
        let mut inner = String::new();
        for (rel_idx, character) in slice.char_indices() {
            let abs_idx = span.range.start + rel_idx;
            if character == OBJECT_REPLACEMENT_CHAR
                && let Some(entry) = content.object_at(abs_idx)
            {
                match &entry.object {
                    InlineObject::Image { asset_id, alt, .. } => {
                        inner.push_str("![");
                        inner.push_str(alt);
                        inner.push_str("](");
                        inner.push_str(asset_id.as_str());
                        inner.push(')');
                    }
                    InlineObject::SmartChip { label, .. } => {
                        inner.push_str(label);
                    }
                    InlineObject::FootnoteRef { index } => {
                        inner.push_str(&format!("[^{index}]"));
                    }
                    InlineObject::Custom { kind, data } => {
                        if config.math_expressions
                            && kind.as_ref() == INLINE_EQUATION_KIND
                            && let Ok(equation) = data.try_as_typed::<InlineEquationData>()
                        {
                            let single_line = equation
                                .source
                                .replace("\r\n", " ")
                                .replace(['\n', '\r'], " ");
                            inner.push('$');
                            inner.push_str(single_line.trim());
                            inner.push('$');
                        } else {
                            inner.push_str(&format!("[{kind}]"));
                        }
                    }
                }
            } else {
                inner.push(character);
            }
        }

        let style = &span.style;
        let mut formatted = inner;
        if style.inline_code == Some(true) {
            formatted = format!("`{formatted}`");
        } else {
            if style
                .weight
                .is_some_and(|weight| weight >= FontWeight::BOLD)
            {
                formatted = format!("**{formatted}**");
            }
            if style.italic == Some(true) {
                formatted = format!("*{formatted}*");
            }
            if style.strikethrough == Some(true) {
                formatted = format!("~~{formatted}~~");
            }
            if style.underline.is_some() && style.link.is_none() {
                formatted = format!("<u>{formatted}</u>");
            }
            match style.baseline_shift {
                Some(BaselineShift::Superscript) => {
                    formatted = format!("<sup>{formatted}</sup>");
                }
                Some(BaselineShift::Subscript) => {
                    formatted = format!("<sub>{formatted}</sub>");
                }
                _ => {}
            }
        }
        if let Some(link) = &style.link {
            formatted = format!("[{formatted}]({})", link.href);
        }
        output.push_str(&formatted);
    }
    output
}

// ============================================================================
// Markdown Decoding (GFM)
// ============================================================================

fn parse_markdown_blocks(
    lines: &[&str],
    config: MarkdownCodecConfig,
    document: &mut Document,
) -> Vec<BlockNode> {
    let mut blocks = Vec::new();
    let mut index = 0usize;
    let mut active_list_id: Option<(bool, ListId)> = None;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            active_list_id = None;
            index += 1;
            continue;
        }

        // Custom block HTML comment round-trip.
        if let Some(rest) = trimmed.strip_prefix("<!-- gpui-rich:")
            && let Some(inner) = rest.strip_suffix("-->")
        {
            active_list_id = None;
            let inner_trimmed = inner.trim();
            let (kind, payload_str) = match inner_trimmed.split_once(' ') {
                Some((k, p)) => (k.trim(), p.trim()),
                None => (inner_trimmed, "null"),
            };
            let data = CustomPayload::from_json(
                serde_json::from_str(payload_str).unwrap_or(serde_json::Value::Null),
            );
            let id = document.alloc_block_id();
            blocks.push(BlockNode::new(
                id,
                BlockKind::raw_leaf(kind, data),
                BlockStyle {
                    space_before_pt: Some(6.0),
                    space_after_pt: Some(8.0),
                    ..BlockStyle::default()
                },
            ));
            index += 1;
            continue;
        }

        // Display math block (`$$ ... $$`).
        if config.math_expressions && trimmed.starts_with("$$") {
            active_list_id = None;
            let after_open = trimmed.get(2..).unwrap_or("");
            if let Some(single_line_inner) = after_open.strip_suffix("$$")
                && !single_line_inner.trim().is_empty()
            {
                let id = document.alloc_block_id();
                blocks.push(BlockNode::new(
                    id,
                    BlockKind::leaf::<EquationBlockSpec>(EquationBlockData::new(
                        single_line_inner.trim(),
                    )),
                    BlockStyle {
                        space_before_pt: Some(8.0),
                        space_after_pt: Some(10.0),
                        ..BlockStyle::default()
                    },
                ));
                index += 1;
                continue;
            }
            if after_open.trim().is_empty() {
                index += 1;
                let mut math_lines = Vec::new();
                while index < lines.len() {
                    if lines[index].trim() == "$$" {
                        index += 1;
                        break;
                    }
                    math_lines.push(lines[index]);
                    index += 1;
                }
                let id = document.alloc_block_id();
                blocks.push(BlockNode::new(
                    id,
                    BlockKind::leaf::<EquationBlockSpec>(EquationBlockData::new(
                        math_lines.join("\n"),
                    )),
                    BlockStyle {
                        space_before_pt: Some(8.0),
                        space_after_pt: Some(10.0),
                        ..BlockStyle::default()
                    },
                ));
                continue;
            }
        }

        // Fenced code blocks (``` or ~~~).
        if let Some((block, end)) = parse_markdown_fence(&lines[index..], config, document) {
            active_list_id = None;
            blocks.push(block);
            index += end;
            continue;
        }

        // Horizontal rule (`---`, `***`, `___`).
        if is_horizontal_rule(trimmed) {
            active_list_id = None;
            let id = document.alloc_block_id();
            blocks.push(BlockNode::new(
                id,
                BlockKind::horizontal_rule(),
                BlockStyle {
                    space_before_pt: Some(10.0),
                    space_after_pt: Some(10.0),
                    ..BlockStyle::default()
                },
            ));
            index += 1;
            continue;
        }

        // ATX Heading (`#` .. `######`).
        if let Some((level, text)) = parse_atx_heading(trimmed) {
            active_list_id = None;
            let id = document.alloc_block_id();
            let content = parse_markdown_inline(text, config);
            blocks.push(BlockNode::new(
                id,
                BlockKind::heading(level, false, content),
                BlockStyle::named(StyleId::heading(level)),
            ));
            index += 1;
            continue;
        }

        // Blockquote (`> ...`).
        if trimmed.starts_with('>') {
            active_list_id = None;
            let mut quote_lines = Vec::new();
            while index < lines.len() {
                let candidate = lines[index].trim_start();
                if let Some(after_gt) = candidate.strip_prefix('>') {
                    quote_lines.push(after_gt.strip_prefix(' ').unwrap_or(after_gt));
                    index += 1;
                } else {
                    break;
                }
            }
            let mut children = parse_markdown_blocks(&quote_lines, config, document);
            if children.is_empty() {
                let child_id = document.alloc_block_id();
                children.push(BlockNode::new(
                    child_id,
                    BlockKind::paragraph(InlineContent::empty()),
                    BlockStyle::default(),
                ));
            }
            let id = document.alloc_block_id();
            blocks.push(BlockNode::new(
                id,
                BlockKind::blockquote(children),
                BlockStyle {
                    indent_start_pt: 16.0,
                    space_before_pt: Some(6.0),
                    space_after_pt: Some(10.0),
                    ..BlockStyle::default()
                },
            ));
            continue;
        }

        // GFM Table: header line + alignment separator line.
        if let Some((block, end)) = parse_markdown_table(&lines[index..], config, document) {
            active_list_id = None;
            blocks.push(block);
            index += end;
            continue;
        }

        // List items (bullet, checklist, ordered).
        if let Some((kind, indent_level, checked, body)) = parse_list_item_line(line) {
            let is_ordered = matches!(kind, ListKind::Ordered(_));
            let list_id = match active_list_id {
                Some((prev_ordered, id)) if prev_ordered == is_ordered => id,
                _ => {
                    let allocated = document.alloc_list_id();
                    let next_id = ListId(allocated.0.max(blocks.len() as u64 + 1));
                    active_list_id = Some((is_ordered, next_id));
                    next_id
                }
            };
            let id = document.alloc_block_id();
            let indent_pt = 24.0 * (f32::from(indent_level) + 1.0);
            let mut style = BlockStyle::default().with_indent(indent_pt, 0.0);
            style.space_after_pt = Some(4.0);
            blocks.push(BlockNode::new(
                id,
                BlockKind::list_item(
                    list_id,
                    kind,
                    indent_level,
                    checked,
                    parse_markdown_inline(body, config),
                ),
                style,
            ));
            index += 1;
            continue;
        }

        // Paragraph: collect contiguous plain lines until blank line or block starter.
        active_list_id = None;
        let mut paragraph_lines = Vec::new();
        while index < lines.len() {
            let current = lines[index];
            let current_trimmed = current.trim();
            if current_trimmed.is_empty()
                || (!paragraph_lines.is_empty()
                    && ((config.math_expressions && current_trimmed.starts_with("$$"))
                        || parse_code_fence_open(current_trimmed).is_some()
                        || is_horizontal_rule(current_trimmed)
                        || parse_atx_heading(current_trimmed).is_some()
                        || current_trimmed.starts_with('>')
                        || parse_list_item_line(current).is_some()))
            {
                break;
            }
            paragraph_lines.push(current);
            index += 1;
        }

        let mut joined = String::new();
        for (line_idx, para_line) in paragraph_lines.iter().enumerate() {
            if line_idx > 0 {
                if paragraph_lines[line_idx - 1].ends_with("  ") {
                    joined.push('\n');
                } else {
                    joined.push(' ');
                }
            }
            joined.push_str(para_line.trim_end());
        }
        let id = document.alloc_block_id();
        blocks.push(BlockNode::new(
            id,
            BlockKind::paragraph(parse_markdown_inline(&joined, config)),
            BlockStyle::default(),
        ));
    }

    blocks
}

pub(crate) fn project_markdown_source(
    source: &SourceBuffer,
    presentation: &MarkdownSourcePresentation,
) -> SourceRichPresentation {
    let config = presentation.config;
    let lines: Vec<_> = source
        .lines()
        .iter()
        .map(|range| &source.text()[range.clone()])
        .collect();
    let mut projection = SourceRichPresentation::default();
    let mut document = Document::new();
    let mut line = 0;
    while let Some(&text) = lines.get(line) {
        let trimmed = text.trim();
        let heading = parse_atx_heading(trimmed);
        if let Some(block_presentation) = parse_source_markdown_fence(
            source,
            &lines,
            line,
            presentation,
            &mut document,
        )
        .or_else(|| {
            (heading.is_none() && !trimmed.starts_with('>'))
                .then(|| {
                    parse_source_markdown_table(source, &lines, line, presentation, &mut document)
                })
                .flatten()
        }) {
            let next_line = block_presentation.lines.end;
            projection.blocks.push(block_presentation);
            line = next_line;
            continue;
        }
        if presentation.paragraph_mode
            && is_source_paragraph_line(text, config)
            && let Some(paragraph) = project_source_paragraph(source, &lines, line, config)
        {
            line = paragraph.lines.end;
            projection.blocks.push(paragraph);
            continue;
        }
        let mut entry = SourceLinePresentation {
            line,
            ..Default::default()
        };
        let mut inline = SourceInlinePresentation {
            line,
            spans: Vec::new(),
        };
        let (body, start, end) = if let Some((level, body)) = heading {
            entry.style = BlockStyle::named(StyleId::heading(level));
            let start = if body.is_empty() {
                text.len()
            } else {
                body.as_ptr() as usize - text.as_ptr() as usize
            };
            let end = start + body.len();
            if start > 0 {
                entry.hidden.push(0..start);
            }
            (body, start, end)
        } else {
            (text, 0, text.len())
        };
        parse_markdown_inline_into(
            body,
            start,
            &InlineStyle::default(),
            config,
            &mut SourceMarkdownInline {
                hidden: &mut entry.hidden,
                spans: &mut inline.spans,
            },
        );
        if end < text.len() {
            entry.hidden.push(end..text.len());
        }
        if !entry.hidden.is_empty() || heading.is_some() {
            projection.lines.push(entry);
        }
        if !inline.spans.is_empty() {
            projection.inline_styles.push(inline);
        }
        line += 1;
    }
    projection
}

fn is_source_paragraph_line(text: &str, config: MarkdownCodecConfig) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && !text.starts_with('\t')
        && !text.starts_with("    ")
        && parse_atx_heading(trimmed).is_none()
        && parse_code_fence_open(trimmed).is_none()
        && !is_horizontal_rule(trimmed)
        && !trimmed.starts_with('>')
        && !trimmed.starts_with("<!--")
        && !trimmed.bytes().all(|byte| matches!(byte, b'=' | b'-'))
        && !(config.math_expressions && trimmed.starts_with("$$"))
        && parse_list_item_line(text).is_none()
}

fn source_paragraph_break(text: &str) -> (usize, char) {
    if text.ends_with("  ") {
        (text.trim_end_matches([' ', '\t']).len(), '\n')
    } else if !text
        .bytes()
        .rev()
        .take_while(|&byte| byte == b'\\')
        .count()
        .is_multiple_of(2)
    {
        (text.len() - 1, '\n')
    } else {
        (text.trim_end_matches([' ', '\t']).len(), ' ')
    }
}

fn project_source_paragraph(
    source: &SourceBuffer,
    lines: &[&str],
    start: usize,
    config: MarkdownCodecConfig,
) -> Option<SourceBlockPresentation> {
    let mut end = start + 1;
    while let Some(&next) = lines.get(end) {
        if next.is_empty()
            && lines.get(end + 1).is_none_or(|line| line.trim().is_empty())
            && source_paragraph_break(lines[end - 1]).1 == '\n'
        {
            // Keep an editable caret stop after a hard break inserted at paragraph end.
            end += 1;
            break;
        }
        if !is_source_paragraph_line(next, config)
            || (looks_like_table_row(next.trim())
                && lines
                    .get(end + 1)
                    .is_some_and(|separator| parse_table_separator(separator.trim()).is_some()))
        {
            break;
        }
        end += 1;
    }
    if end == start + 1 {
        return None;
    }

    let source_range = source.lines()[start].start..source.lines()[end - 1].end;
    let mut projected = String::with_capacity(source_range.len());
    let mut substitutions = Vec::with_capacity(end - start - 1);
    let mut copied_from = source_range.start;
    for (line, text) in lines.iter().enumerate().take(end - 1).skip(start) {
        let (trimmed_len, separator) = source_paragraph_break(text);
        let break_start = source.lines()[line].start + trimmed_len;
        let continuation = lines[line + 1];
        let indent = continuation.len() - continuation.trim_start_matches([' ', '\t']).len();
        let break_end = source.lines()[line + 1].start + indent;
        projected.push_str(&source.text()[copied_from..break_start]);
        let insert_at = projected.len();
        projected.push(separator);
        substitutions.push(SourceChange {
            old: break_start..break_end,
            new: insert_at..projected.len(),
        });
        copied_from = break_end;
    }
    projected.push_str(&source.text()[copied_from..source_range.end]);

    let mut hidden = Vec::new();
    let mut spans = Vec::new();
    parse_markdown_inline_into(
        &projected,
        0,
        &InlineStyle::default(),
        config,
        &mut SourceMarkdownInline {
            hidden: &mut hidden,
            spans: &mut spans,
        },
    );
    let mut content = InlineContent::empty();
    content.is_ascii = projected.is_ascii();
    content.utf16_len = if content.is_ascii {
        projected.len()
    } else {
        projected.encode_utf16().count()
    };
    content.text = projected;
    let mut end_of_span = 0;
    for span in spans {
        if end_of_span < span.range.start {
            content.spans.push(StyleSpan {
                range: end_of_span..span.range.start,
                style: InlineStyle::default(),
            });
        }
        end_of_span = span.range.end;
        content.spans.push(span);
    }
    if end_of_span < content.len() {
        content.spans.push(StyleSpan {
            range: end_of_span..content.len(),
            style: InlineStyle::default(),
        });
    }
    Some(SourceBlockPresentation {
        lines: start..end,
        block: BlockNode::new(
            BlockId(0),
            BlockKind::paragraph(content),
            BlockStyle::default(),
        ),
        interaction: SourceBlockInteraction::Interactive,
        mapping: SourceBlockMapping::Text(SourceTextMap {
            source: source_range,
            substitutions,
            hidden,
        }),
    })
}

fn code_fence_language_range(line_text: &str, line_start: usize, fence_len: usize) -> Range<usize> {
    let leading_ws = line_text.len() - line_text.trim_start().len();
    let after_fence = leading_ws + fence_len;
    let rest = line_text.get(after_fence..).unwrap_or("");
    let ws_before_lang = rest.len() - rest.trim_start().len();
    let lang_start_local = after_fence + ws_before_lang;
    let lang_rest = line_text.get(lang_start_local..).unwrap_or("");
    let lang_len = lang_rest.split_whitespace().next().map_or(0, str::len);
    if lang_len == 0 {
        let insertion = line_start + after_fence;
        insertion..insertion
    } else {
        let start = line_start + lang_start_local;
        start..start + lang_len
    }
}

fn parse_markdown_fence(
    lines: &[&str],
    config: MarkdownCodecConfig,
    document: &mut Document,
) -> Option<(BlockNode, usize)> {
    let (fence_char, fence_len, language) = parse_code_fence_open(lines.first()?.trim())?;
    let body = &lines[1..];
    let close = body
        .iter()
        .position(|line| is_code_fence_close(line.trim(), fence_char, fence_len));
    let text = body[..close.unwrap_or(body.len())].join("\n");
    let (kind, style) = match language.as_deref() {
        Some(language) if config.mermaid_fences && language.eq_ignore_ascii_case("mermaid") => (
            BlockKind::leaf::<MermaidSpec>(MermaidData::new(text)),
            BlockStyle {
                space_before_pt: Some(6.0),
                space_after_pt: Some(10.0),
                ..BlockStyle::default()
            },
        ),
        Some(language) if config.math_expressions && language.eq_ignore_ascii_case("math") => (
            BlockKind::leaf::<EquationBlockSpec>(EquationBlockData::new(text)),
            BlockStyle {
                space_before_pt: Some(8.0),
                space_after_pt: Some(10.0),
                ..BlockStyle::default()
            },
        ),
        _ => (
            BlockKind::code_block(language, InlineContent::plain(text)),
            BlockStyle::named(StyleId::CODE_BLOCK),
        ),
    };
    Some((
        BlockNode::new(document.alloc_block_id(), kind, style),
        close.map_or(lines.len(), |end| end + 2),
    ))
}

fn parse_markdown_table(
    lines: &[&str],
    config: MarkdownCodecConfig,
    document: &mut Document,
) -> Option<(BlockNode, usize)> {
    let header = lines.first()?.trim();
    if !looks_like_table_row(header) {
        return None;
    }
    let alignments = parse_table_separator(lines.get(1)?.trim())?;
    let header_cells = split_table_row(header);
    let col_count = header_cells.len().max(alignments.len()).max(1);
    let mut rows = vec![build_markdown_table_row(
        &header_cells,
        &alignments,
        col_count,
        true,
        config,
        document,
    )];
    for row in lines[2..]
        .iter()
        .map(|line| line.trim())
        .take_while(|line| looks_like_table_row(line))
    {
        rows.push(build_markdown_table_row(
            &split_table_row(row),
            &alignments,
            col_count,
            false,
            config,
            document,
        ));
    }
    let len = rows.len() + 1;
    let block = BlockNode::new(
        document.alloc_block_id(),
        BlockKind::table(TableBlock {
            columns: vec![ColumnSpec::Auto; col_count],
            rows,
            column_kinds: Default::default(),
            border_style: TableBorderStyle::default(),
        }),
        BlockStyle::default(),
    );
    Some((block, len))
}

fn parse_source_markdown_fence(
    source: &SourceBuffer,
    all_lines: &[&str],
    line_index: usize,
    presentation: &MarkdownSourcePresentation,
    document: &mut Document,
) -> Option<SourceBlockPresentation> {
    let config = presentation.config;
    let lines = all_lines.get(line_index..)?;
    let opening_line = *lines.first()?;
    let (fence_char, fence_len, language) = parse_code_fence_open(opening_line.trim())?;
    let body = lines.get(1..).unwrap_or(&[]);
    let close = body
        .iter()
        .position(|line| is_code_fence_close(line.trim(), fence_char, fence_len));
    let body_line_count = close.unwrap_or(body.len());
    let len = close.map_or(lines.len(), |end| end + 2);
    let text = body.get(..body_line_count).unwrap_or(&[]).join("\n");

    if let Some(language_name) = language.as_deref() {
        for codec in &presentation.custom_fences {
            if codec.language.eq_ignore_ascii_case(language_name)
                && let Some(mut block) = (codec.parse)(&text)
            {
                block.id = document.alloc_block_id();
                return Some(SourceBlockPresentation {
                    lines: line_index..line_index + len,
                    block,
                    interaction: codec.interaction,
                    mapping: SourceBlockMapping::Opaque,
                });
            }
        }
    }

    match language.as_deref() {
        Some(language_name)
            if config.mermaid_fences && language_name.eq_ignore_ascii_case("mermaid") =>
        {
            let block = BlockNode::new(
                document.alloc_block_id(),
                BlockKind::leaf::<MermaidSpec>(MermaidData::new(text)),
                BlockStyle {
                    space_before_pt: Some(6.0),
                    space_after_pt: Some(10.0),
                    ..BlockStyle::default()
                },
            );
            Some(SourceBlockPresentation {
                lines: line_index..line_index + len,
                block,
                interaction: presentation.fence_interaction,
                mapping: SourceBlockMapping::Opaque,
            })
        }
        Some(language_name)
            if config.math_expressions && language_name.eq_ignore_ascii_case("math") =>
        {
            let block = BlockNode::new(
                document.alloc_block_id(),
                BlockKind::leaf::<EquationBlockSpec>(EquationBlockData::new(text)),
                BlockStyle {
                    space_before_pt: Some(8.0),
                    space_after_pt: Some(10.0),
                    ..BlockStyle::default()
                },
            );
            Some(SourceBlockPresentation {
                lines: line_index..line_index + len,
                block,
                interaction: presentation.fence_interaction,
                mapping: SourceBlockMapping::Opaque,
            })
        }
        _ => {
            let open_range = source.lines().get(line_index)?;
            let language_range =
                code_fence_language_range(opening_line, open_range.start, fence_len);
            let body_lines = source
                .lines()
                .get(line_index + 1..line_index + 1 + body_line_count)
                .unwrap_or(&[])
                .to_vec();
            let closing_line = close.map(|end| line_index + 1 + end);
            let block = BlockNode::new(
                document.alloc_block_id(),
                BlockKind::code_block(language, InlineContent::plain(text)),
                BlockStyle::named(StyleId::CODE_BLOCK),
            );
            Some(SourceBlockPresentation {
                lines: line_index..line_index + len,
                block,
                interaction: presentation.code_block_interaction,
                mapping: SourceBlockMapping::CodeBlock {
                    language: language_range,
                    body_lines,
                    closing_line,
                },
            })
        }
    }
}

fn source_inline_from_spans(text: &str, spans: &[StyleSpan]) -> InlineContent {
    let mut content = InlineContent::empty();
    let mut end = 0;
    for span in spans {
        if span.range.start >= end && span.range.end <= text.len() {
            content.push_text(&text[end..span.range.start], InlineStyle::default());
            content.push_text(&text[span.range.clone()], span.style.clone());
            end = span.range.end;
        }
    }
    content.push_text(&text[end..], InlineStyle::default());
    content
}

fn split_table_row_ranges(line: &str, line_start: usize) -> Vec<Range<usize>> {
    let trim_start = line.len() - line.trim_start().len();
    let trim_end = line.trim_end().len();
    if trim_start >= trim_end {
        return Vec::new();
    }
    let trimmed = &line[trim_start..trim_end];
    let inner_start_rel = if trimmed.starts_with('|') { 1 } else { 0 };
    let inner_end_rel = if trimmed.len() > inner_start_rel && trimmed.ends_with('|') {
        let mut backslashes = 0usize;
        for byte in trimmed[..trimmed.len() - 1].bytes().rev() {
            if byte == b'\\' {
                backslashes += 1;
            } else {
                break;
            }
        }
        if backslashes.is_multiple_of(2) {
            trimmed.len() - 1
        } else {
            trimmed.len()
        }
    } else {
        trimmed.len()
    };
    let inner = &trimmed[inner_start_rel..inner_end_rel];
    let base = line_start + trim_start + inner_start_rel;
    let mut ranges = Vec::new();
    let mut seg_start = 0usize;
    let mut escaped = false;
    let push_cell_range = |ranges: &mut Vec<Range<usize>>, start: usize, end: usize| {
        let segment = &inner[start..end];
        let mut cell_start = start;
        let mut cell_end = end;
        if segment.starts_with(' ') && cell_start < cell_end {
            cell_start += 1;
        }
        if inner[cell_start..cell_end].ends_with(' ') && cell_start < cell_end {
            cell_end -= 1;
        }
        ranges.push(base + cell_start..base + cell_end);
    };
    for (byte_offset, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            push_cell_range(&mut ranges, seg_start, byte_offset);
            seg_start = byte_offset + 1;
        }
    }
    push_cell_range(&mut ranges, seg_start, inner.len());
    ranges
}

fn build_source_table_row(
    source: &SourceBuffer,
    line_index: usize,
    alignments: &[TextAlign],
    col_count: usize,
    is_header: bool,
    config: MarkdownCodecConfig,
    document: &mut Document,
) -> (TableRow, Vec<SourceTableCellMap>) {
    let line_range = source.lines().get(line_index).cloned().unwrap_or(0..0);
    let line_text = source.text().get(line_range.clone()).unwrap_or("");
    let raw_ranges = split_table_row_ranges(line_text, line_range.start);
    let fallback_offset = raw_ranges.last().map_or(line_range.end, |range| range.end);
    let mut cells = Vec::with_capacity(col_count);
    let mut cell_maps = Vec::with_capacity(col_count);
    for col in 0..col_count {
        let range = raw_ranges
            .get(col)
            .cloned()
            .unwrap_or(fallback_offset..fallback_offset);
        let cell_text = source.text().get(range.clone()).unwrap_or("");
        let mut hidden = Vec::new();
        let mut spans = Vec::new();
        parse_markdown_inline_into(
            cell_text,
            0,
            &InlineStyle::default(),
            config,
            &mut SourceMarkdownInline {
                hidden: &mut hidden,
                spans: &mut spans,
            },
        );
        let content = source_inline_from_spans(cell_text, &spans);
        let align = alignments.get(col).copied().unwrap_or(TextAlign::Left);
        let cell_id = document.alloc_block_id();
        let para_id = document.alloc_block_id();
        cells.push(TableCell::simple(
            cell_id,
            vec![BlockNode::new(
                para_id,
                BlockKind::paragraph(content),
                BlockStyle::default().with_align(align),
            )],
        ));
        cell_maps.push(SourceTableCellMap { range, hidden });
    }
    (TableRow { is_header, cells }, cell_maps)
}

fn parse_source_markdown_table(
    source: &SourceBuffer,
    all_lines: &[&str],
    line_index: usize,
    presentation: &MarkdownSourcePresentation,
    document: &mut Document,
) -> Option<SourceBlockPresentation> {
    let config = presentation.config;
    let lines = all_lines.get(line_index..)?;
    let header = lines.first()?.trim();
    if !looks_like_table_row(header) {
        return None;
    }
    let alignments = parse_table_separator(lines.get(1)?.trim())?;
    let header_cells = split_table_row(header);
    let col_count = header_cells.len().max(alignments.len()).max(1);
    let mut rows = Vec::new();
    let mut row_lines = Vec::new();
    let mut cell_maps = Vec::new();

    let (header_row, header_map) = build_source_table_row(
        source,
        line_index,
        &alignments,
        col_count,
        true,
        config,
        document,
    );
    rows.push(header_row);
    row_lines.push(line_index);
    cell_maps.push(header_map);

    for (offset, row_text) in lines
        .get(2..)
        .unwrap_or(&[])
        .iter()
        .enumerate()
        .take_while(|(_, line)| looks_like_table_row(line.trim()))
    {
        let _ = row_text;
        let abs_line = line_index + 2 + offset;
        let (body_row, body_map) = build_source_table_row(
            source,
            abs_line,
            &alignments,
            col_count,
            false,
            config,
            document,
        );
        rows.push(body_row);
        row_lines.push(abs_line);
        cell_maps.push(body_map);
    }

    let len = rows.len() + 1;
    let block = BlockNode::new(
        document.alloc_block_id(),
        BlockKind::table(TableBlock {
            columns: vec![ColumnSpec::Auto; col_count],
            rows,
            column_kinds: Default::default(),
            border_style: TableBorderStyle::default(),
        }),
        BlockStyle::default(),
    );
    Some(SourceBlockPresentation {
        lines: line_index..line_index + len,
        block,
        interaction: presentation.table_interaction,
        mapping: SourceBlockMapping::Table {
            row_lines,
            separator_line: line_index + 1,
            cells: cell_maps,
        },
    })
}

fn replace_fence_body_edits(
    source: &SourceBuffer,
    lines: Range<usize>,
    new_body: &str,
) -> Option<Vec<SourceEdit>> {
    let open_range = source.lines().get(lines.start)?;
    let open_text = source.text().get(open_range.clone())?;
    let (fence_char, fence_len, _) = parse_code_fence_open(open_text.trim())?;
    let line_break = source.line_break_at(lines.start);
    let normalized = new_body.replace("\r\n", "\n").replace('\n', line_break);
    let has_closing = lines.end > lines.start + 1
        && source
            .lines()
            .get(lines.end - 1)
            .and_then(|range| source.text().get(range.clone()))
            .is_some_and(|line| is_code_fence_close(line.trim(), fence_char, fence_len));
    if has_closing {
        let close_line = lines.end - 1;
        let body_start = source.lines().get(lines.start + 1)?.start;
        let body_end = source.lines().get(close_line)?.start;
        let replacement = if normalized.is_empty() {
            String::new()
        } else {
            format!("{normalized}{line_break}")
        };
        Some(vec![SourceEdit {
            range: body_start..body_end,
            text: replacement,
        }])
    } else if lines.start + 1 < lines.end {
        let body_start = source.lines().get(lines.start + 1)?.start;
        let body_end = source.lines().get(lines.end - 1)?.end;
        Some(vec![SourceEdit {
            range: body_start..body_end,
            text: normalized,
        }])
    } else {
        let insertion = open_range.end;
        let replacement = if normalized.is_empty() {
            String::new()
        } else {
            format!("{line_break}{normalized}")
        };
        Some(vec![SourceEdit {
            range: insertion..insertion,
            text: replacement,
        }])
    }
}

pub(crate) fn serialize_markdown_source_block(
    source: &SourceBuffer,
    lines: Range<usize>,
    block: &BlockNode,
    presentation: &MarkdownSourcePresentation,
) -> Option<Vec<SourceEdit>> {
    if lines.is_empty() || lines.end > source.lines().len() {
        return None;
    }
    for codec in &presentation.custom_fences {
        if let Some(body) = (codec.serialize)(block) {
            return replace_fence_body_edits(source, lines, &body);
        }
    }
    if let Ok(mermaid) = block.kind.read_data::<MermaidSpec>() {
        return replace_fence_body_edits(source, lines, &mermaid.source);
    }
    if let Ok(equation) = block.kind.read_data::<EquationBlockSpec>() {
        return replace_fence_body_edits(source, lines, &equation.source);
    }
    if let Some(code_data) = block.kind.code_block_data()
        && let Some(content) = block.kind.inline_content()
    {
        let open_range = source.lines().get(lines.start)?;
        let open_text = source.text().get(open_range.clone())?;
        let (_, fence_len, _) = parse_code_fence_open(open_text.trim())?;
        let language_range = code_fence_language_range(open_text, open_range.start, fence_len);
        let mut edits = Vec::new();
        edits.push(SourceEdit {
            range: language_range,
            text: code_data.language.clone().unwrap_or_default(),
        });
        if let Some(body_edits) = replace_fence_body_edits(source, lines, &content.text) {
            edits.extend(body_edits);
        }
        return Some(edits);
    }
    None
}

fn find_markdown_table_containing(
    source: &SourceBuffer,
    target_line: usize,
) -> Option<(usize, usize, usize)> {
    let lines: Vec<&str> = source
        .lines()
        .iter()
        .map(|range| &source.text()[range.clone()])
        .collect();
    let mut line = 0;
    while let Some(&text) = lines.get(line) {
        let trimmed = text.trim();
        if let Some((fence_char, fence_len, _)) = parse_code_fence_open(trimmed) {
            let body = lines.get(line + 1..).unwrap_or(&[]);
            let close = body
                .iter()
                .position(|candidate| is_code_fence_close(candidate.trim(), fence_char, fence_len));
            line += close.map_or(lines.len() - line, |end| end + 2);
            continue;
        }
        if parse_atx_heading(trimmed).is_none()
            && !trimmed.starts_with('>')
            && looks_like_table_row(trimmed)
            && let Some(alignments) = lines
                .get(line + 1)
                .and_then(|sep| parse_table_separator(sep.trim()))
        {
            let col_count = split_table_row(trimmed).len().max(alignments.len()).max(1);
            let body_count = lines
                .get(line + 2..)
                .unwrap_or(&[])
                .iter()
                .take_while(|candidate| looks_like_table_row(candidate.trim()))
                .count();
            let end = line + 2 + body_count;
            if target_line >= line && target_line < end {
                return Some((line, end, col_count));
            }
            line = end;
            continue;
        }
        line += 1;
    }
    None
}

fn table_column_at_offset(source: &SourceBuffer, line_index: usize, offset: usize) -> usize {
    let Some(line_range) = source.lines().get(line_index) else {
        return 0;
    };
    let Some(line_text) = source.text().get(line_range.clone()) else {
        return 0;
    };
    let ranges = split_table_row_ranges(line_text, line_range.start);
    for (col, range) in ranges.iter().enumerate() {
        if offset <= range.end {
            return col;
        }
    }
    ranges.len().saturating_sub(1)
}

fn table_pipe_positions(line: &str, line_start: usize) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut escaped = false;
    for (offset, ch) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            positions.push(line_start + offset);
        }
    }
    positions
}

pub(crate) fn plan_markdown_source_edit(
    source: &SourceBuffer,
    selection: Range<usize>,
    command: &RichCommand,
    presentation: &MarkdownSourcePresentation,
) -> Option<Vec<SourceEdit>> {
    let (target_line, _) = source.line_position(selection.start)?;
    match command {
        RichCommand::SplitBlock | RichCommand::InsertSoftBreak if presentation.paragraph_mode => {
            let text = source
                .text()
                .get(source.lines().get(target_line)?.clone())?;
            if !is_source_paragraph_line(text, presentation.config) {
                return None;
            }
            let separator = source.line_break_at(target_line);
            let text = if matches!(command, RichCommand::SplitBlock) {
                separator.repeat(2)
            } else {
                format!("  {separator}")
            };
            Some(vec![SourceEdit {
                range: selection,
                text,
            }])
        }
        RichCommand::SetCodeBlockLanguage(language) => {
            let lines: Vec<&str> = source
                .lines()
                .iter()
                .map(|range| &source.text()[range.clone()])
                .collect();
            let mut line = 0;
            while let Some(&text) = lines.get(line) {
                if let Some((fence_char, fence_len, _)) = parse_code_fence_open(text.trim()) {
                    let body = lines.get(line + 1..).unwrap_or(&[]);
                    let close = body.iter().position(|candidate| {
                        is_code_fence_close(candidate.trim(), fence_char, fence_len)
                    });
                    let end = line + close.map_or(lines.len() - line, |close_at| close_at + 2);
                    if target_line >= line && target_line < end {
                        let open_range = source.lines().get(line)?;
                        let lang_range =
                            code_fence_language_range(text, open_range.start, fence_len);
                        return Some(vec![SourceEdit {
                            range: lang_range,
                            text: language.clone().unwrap_or_default(),
                        }]);
                    }
                    line = end;
                    continue;
                }
                line += 1;
            }
            None
        }
        RichCommand::InsertTableRow { after } => {
            let (table_start, table_end, col_count) =
                find_markdown_table_containing(source, target_line)?;
            let header_range = source.lines().get(table_start)?;
            let header_text = source.text().get(header_range.clone())?;
            let indent = &header_text[..header_text.len() - header_text.trim_start().len()];
            let mut row_text = String::from(indent);
            row_text.push('|');
            for _ in 0..col_count {
                row_text.push_str("  |");
            }
            let line_break = source.line_break_at(table_start);
            let insert_line = if target_line == table_start {
                table_start + 2
            } else if *after {
                (target_line + 1).max(table_start + 2)
            } else {
                target_line.max(table_start + 2)
            };
            if insert_line < table_end {
                let offset = source.lines().get(insert_line)?.start;
                Some(vec![SourceEdit {
                    range: offset..offset,
                    text: format!("{row_text}{line_break}"),
                }])
            } else {
                let last_end = source.lines().get(table_end - 1)?.end;
                Some(vec![SourceEdit {
                    range: last_end..last_end,
                    text: format!("{line_break}{row_text}"),
                }])
            }
        }
        RichCommand::DeleteTableRow => {
            let (table_start, table_end, _) = find_markdown_table_containing(source, target_line)?;
            if target_line < table_start + 2 || target_line >= table_end {
                return None;
            }
            let line_range = source.lines().get(target_line)?.clone();
            let delete_range = if let Some(next) = source.lines().get(target_line + 1) {
                line_range.start..next.start
            } else if let Some(prev) = target_line
                .checked_sub(1)
                .and_then(|prev| source.lines().get(prev))
            {
                prev.end..line_range.end
            } else {
                line_range
            };
            Some(vec![SourceEdit {
                range: delete_range,
                text: String::new(),
            }])
        }
        RichCommand::InsertTableColumn { after } => {
            let (table_start, table_end, col_count) =
                find_markdown_table_containing(source, target_line)?;
            let col_index = table_column_at_offset(source, target_line, selection.start)
                .min(col_count.saturating_sub(1));
            let insert_col = if *after { col_index + 1 } else { col_index };
            let mut edits = Vec::new();
            for line_index in table_start..table_end {
                let line_range = source.lines().get(line_index)?;
                let line_text = source.text().get(line_range.clone())?;
                let pipes = table_pipe_positions(line_text, line_range.start);
                let is_sep = line_index == table_start + 1;
                let cell_snippet = if is_sep { " --- |" } else { "  |" };
                let insert_at = if let Some(&pipe_offset) = pipes.get(insert_col) {
                    pipe_offset + 1
                } else {
                    line_range.end
                };
                let text = if pipes.get(insert_col).is_some() || line_text.trim_end().ends_with('|')
                {
                    cell_snippet.to_owned()
                } else {
                    format!(" |{cell_snippet}")
                };
                edits.push(SourceEdit {
                    range: insert_at..insert_at,
                    text,
                });
            }
            Some(edits)
        }
        RichCommand::DeleteTableColumn => {
            let (table_start, table_end, col_count) =
                find_markdown_table_containing(source, target_line)?;
            if col_count <= 1 {
                return None;
            }
            let col_index =
                table_column_at_offset(source, target_line, selection.start).min(col_count - 1);
            let mut edits = Vec::new();
            for line_index in table_start..table_end {
                let line_range = source.lines().get(line_index)?;
                let line_text = source.text().get(line_range.clone())?;
                let pipes = table_pipe_positions(line_text, line_range.start);
                if let (Some(&left), Some(&right)) =
                    (pipes.get(col_index), pipes.get(col_index + 1))
                {
                    edits.push(SourceEdit {
                        range: left + 1..right + 1,
                        text: String::new(),
                    });
                }
            }
            (!edits.is_empty()).then_some(edits)
        }
        RichCommand::SetTextAlign(align) => {
            let (table_start, _, col_count) = find_markdown_table_containing(source, target_line)?;
            let col_index = table_column_at_offset(source, target_line, selection.start)
                .min(col_count.saturating_sub(1));
            let sep_line = table_start + 1;
            let sep_range = source.lines().get(sep_line)?;
            let sep_text = source.text().get(sep_range.clone())?;
            let sep_cells = split_table_row_ranges(sep_text, sep_range.start);
            let target_cell = sep_cells.get(col_index)?.clone();
            let marker = match align {
                TextAlign::Center => ":---:",
                TextAlign::Right => "---:",
                TextAlign::Left | TextAlign::Justify => "---",
            };
            Some(vec![SourceEdit {
                range: target_cell,
                text: marker.to_owned(),
            }])
        }
        _ => None,
    }
}

fn parse_code_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let fence_len = trimmed.chars().take_while(|&ch| ch == first).count();
    if fence_len < 3 {
        return None;
    }
    let rest = trimmed[fence_len..].trim();
    if first == '`' && rest.contains('`') {
        return None;
    }
    let language = if rest.is_empty() {
        None
    } else {
        Some(rest.split_whitespace().next().unwrap_or(rest).to_string())
    };
    Some((first, fence_len, language))
}

fn is_code_fence_close(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&ch| ch == fence_char).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(ch, '-' | '*' | '_') {
            match marker {
                None => {
                    marker = Some(ch);
                    count += 1;
                }
                Some(prev) if prev == ch => count += 1,
                _ => return false,
            }
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_atx_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&byte| byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let content = rest.trim();
    let before_closing = content.trim_end_matches('#');
    let content = if before_closing.is_empty() || before_closing.ends_with([' ', '\t']) {
        before_closing.trim_end()
    } else {
        content
    };
    Some((hashes as u8, content))
}

fn parse_list_item_line(line: &str) -> Option<(ListKind, u8, Option<bool>, &str)> {
    let leading_spaces: usize = line
        .chars()
        .take_while(|&ch| ch == ' ' || ch == '\t')
        .map(|ch| if ch == '\t' { 2 } else { 1 })
        .sum();
    let indent_level = (leading_spaces / 2).min(6) as u8;
    let trimmed = line.trim_start();

    for bullet in ["- ", "* ", "+ "] {
        if let Some(body) = trimmed.strip_prefix(bullet) {
            if let Some(task_body) = body
                .strip_prefix("[ ] ")
                .or_else(|| body.strip_prefix("[] "))
            {
                return Some((ListKind::Checklist, indent_level, Some(false), task_body));
            }
            if let Some(task_body) = body
                .strip_prefix("[x] ")
                .or_else(|| body.strip_prefix("[X] "))
            {
                return Some((ListKind::Checklist, indent_level, Some(true), task_body));
            }
            return Some((ListKind::Bullet, indent_level, None, body));
        }
    }

    let digit_count = trimmed
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digit_count > 0
        && let Some(after_digits) = trimmed.get(digit_count..)
        && let Some(body) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
    {
        return Some((
            ListKind::Ordered(NumberStyle::Decimal),
            indent_level,
            None,
            body,
        ));
    }

    None
}

fn looks_like_table_row(trimmed: &str) -> bool {
    trimmed.contains('|')
}

fn split_table_row(trimmed: &str) -> Vec<String> {
    let inner = trimmed
        .strip_prefix('|')
        .unwrap_or(trimmed)
        .strip_suffix('|')
        .unwrap_or(trimmed.strip_prefix('|').unwrap_or(trimmed));
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    cells.push(current.trim().to_string());
    cells
}

fn parse_table_separator(trimmed: &str) -> Option<Vec<TextAlign>> {
    if !trimmed.contains('-') || !trimmed.contains('|') {
        return None;
    }
    let parts = split_table_row(trimmed);
    if parts.is_empty() {
        return None;
    }
    let mut alignments = Vec::with_capacity(parts.len());
    for part in parts {
        let cell = part.trim();
        if cell.is_empty() {
            return None;
        }
        let left_colon = cell.starts_with(':');
        let right_colon = cell.ends_with(':');
        let core = cell.trim_matches(':');
        if core.is_empty() || !core.bytes().all(|byte| byte == b'-') {
            return None;
        }
        let align = match (left_colon, right_colon) {
            (true, true) => TextAlign::Center,
            (false, true) => TextAlign::Right,
            _ => TextAlign::Left,
        };
        alignments.push(align);
    }
    Some(alignments)
}

fn build_markdown_table_row(
    raw_cells: &[String],
    alignments: &[TextAlign],
    col_count: usize,
    is_header: bool,
    config: MarkdownCodecConfig,
    document: &mut Document,
) -> TableRow {
    let mut cells = Vec::with_capacity(col_count);
    for col in 0..col_count {
        let raw = raw_cells.get(col).map(String::as_str).unwrap_or("");
        let align = alignments.get(col).copied().unwrap_or(TextAlign::Left);
        let cell_id = document.alloc_block_id();
        let para_id = document.alloc_block_id();
        let normalized = raw.replace("<br>", "\n").replace("<br/>", "\n");
        let content = parse_markdown_inline(&normalized, config);
        cells.push(TableCell::simple(
            cell_id,
            vec![BlockNode::new(
                para_id,
                BlockKind::paragraph(content),
                BlockStyle::default().with_align(align),
            )],
        ));
    }
    TableRow { is_header, cells }
}

fn parse_markdown_inline(input: &str, config: MarkdownCodecConfig) -> InlineContent {
    let mut output = InlineContent::empty();
    parse_markdown_inline_into(input, 0, &InlineStyle::default(), config, &mut output);
    output
}

fn parse_markdown_inline_math(rest: &str) -> Option<(&str, usize)> {
    if !rest.starts_with('$') || rest.starts_with("$$") {
        return None;
    }
    let after_open = rest.get(1..)?;
    let first_char = after_open.chars().next()?;
    if first_char.is_whitespace() || first_char == '$' {
        return None;
    }

    let bytes = after_open.as_bytes();
    let mut offset = 0usize;
    let mut escaped = false;
    while offset < bytes.len() {
        let byte = bytes[offset];
        if escaped {
            escaped = false;
            offset += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            offset += 1;
            continue;
        }
        if byte == b'$' {
            // Reject double-dollar inside inline math and trailing whitespace before closing `$`.
            if bytes.get(offset + 1) == Some(&b'$') {
                return None;
            }
            let inner = after_open.get(..offset)?;
            if inner.is_empty() || inner.chars().last().is_some_and(char::is_whitespace) {
                return None;
            }
            // Reject currency-like `$5 and $10` where the closing `$` is immediately followed by a digit.
            if bytes.get(offset + 1).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            return Some((inner, offset + 2));
        }
        offset += 1;
    }
    None
}

trait MarkdownInlineOutput {
    fn text(&mut self, text: &str, range: Range<usize>, style: &InlineStyle);

    fn syntax(&mut self, _range: Range<usize>) {}

    fn object(&mut self, _style: &InlineStyle, _object: impl FnOnce() -> InlineObject) {}
}

impl MarkdownInlineOutput for InlineContent {
    fn text(&mut self, text: &str, _range: Range<usize>, style: &InlineStyle) {
        self.push_text(text, style.clone());
    }

    fn object(&mut self, style: &InlineStyle, object: impl FnOnce() -> InlineObject) {
        self.push_object(object(), style.clone());
    }
}

struct SourceMarkdownInline<'a> {
    hidden: &'a mut Vec<Range<usize>>,
    spans: &'a mut Vec<StyleSpan>,
}

impl MarkdownInlineOutput for SourceMarkdownInline<'_> {
    fn text(&mut self, _text: &str, range: Range<usize>, style: &InlineStyle) {
        if !range.is_empty() && *style != InlineStyle::default() {
            if let Some(last) = self.spans.last_mut()
                && last.range.end == range.start
                && last.style == *style
            {
                last.range.end = range.end;
            } else {
                self.spans.push(StyleSpan {
                    range,
                    style: style.clone(),
                });
            }
        }
    }

    fn syntax(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.hidden.push(range);
        }
    }
}

fn parse_markdown_inline_into(
    input: &str,
    base: usize,
    active_style: &InlineStyle,
    config: MarkdownCodecConfig,
    output: &mut impl MarkdownInlineOutput,
) {
    let mut cursor = 0;
    let mut literal_start = 0;
    while let Some(rest) = input.get(cursor..).filter(|rest| !rest.is_empty()) {
        let flush_literal = |output: &mut _, start: usize, end: usize| {
            MarkdownInlineOutput::text(
                output,
                &input[start..end],
                base + start..base + end,
                active_style,
            );
        };
        let offset = base + cursor;
        let consumed = if rest.starts_with('\\')
            && let Some(ch) = rest.chars().nth(1)
        {
            flush_literal(output, literal_start, cursor);
            output.syntax(offset..offset + 1);
            let end = 1 + ch.len_utf8();
            output.text(&rest[1..end], offset + 1..offset + end, active_style);
            end
        } else if config.math_expressions
            && let Some((math_source, consumed)) = parse_markdown_inline_math(rest)
        {
            flush_literal(output, literal_start, cursor);
            output.object(active_style, || {
                InlineObject::custom::<InlineEquationSpec>(InlineEquationData::new(math_source))
            });
            consumed
        } else if rest.starts_with("![")
            && let Some((alt, src, consumed)) = parse_md_link_or_image(rest, 2)
            && let Ok(asset_id) = ImageAssetId::new(src)
        {
            flush_literal(output, literal_start, cursor);
            output.object(active_style, || InlineObject::Image {
                asset_id,
                alt: alt.to_owned(),
                width_pt: 240.0,
                height_pt: 150.0,
                valign: InlineVAlign::Baseline,
            });
            consumed
        } else if let Some(footnote) = rest.strip_prefix("[^")
            && let Some(close) = footnote.find(']')
            && let Ok(index) = footnote[..close].parse::<u32>()
        {
            flush_literal(output, literal_start, cursor);
            output.object(active_style, || InlineObject::FootnoteRef { index });
            close + 3
        } else if let Some((inner, consumed, overlay, literal)) = markdown_style_span(rest) {
            flush_literal(output, literal_start, cursor);
            let start = offset + (inner.as_ptr() as usize - rest.as_ptr() as usize);
            let end = start + inner.len();
            output.syntax(offset..start);
            let style = active_style.merge(&overlay);
            if literal {
                output.text(inner, start..end, &style);
            } else {
                parse_markdown_inline_into(inner, start, &style, config, output);
            }
            output.syntax(end..offset + consumed);
            consumed
        } else {
            let Some(character) = rest.chars().next() else {
                break;
            };
            cursor += character.len_utf8();
            continue;
        };
        cursor += consumed;
        literal_start = cursor;
    }
    output.text(
        &input[literal_start..],
        base + literal_start..base + input.len(),
        active_style,
    );
}

fn markdown_style_span(rest: &str) -> Option<(&str, usize, InlineStyle, bool)> {
    if let Some(tail) = rest.strip_prefix('`')
        && let Some(close) = tail.find('`')
    {
        return Some((&tail[..close], close + 2, InlineStyle::code(), true));
    }
    if rest.starts_with('[')
        && let Some((label, href, consumed)) = parse_md_link_or_image(rest, 1)
    {
        return Some((
            label,
            consumed,
            InlineStyle::default().with_link(href),
            false,
        ));
    }
    if rest.starts_with('<')
        && let Some((inner, consumed, overlay)) = parse_inline_html_tag(rest)
    {
        return Some((inner, consumed, overlay, false));
    }
    let (marker, overlay) = if rest.starts_with("**") || rest.starts_with("__") {
        (&rest[..2], InlineStyle::bold())
    } else if rest.starts_with("~~") {
        ("~~", InlineStyle::default().with_strikethrough(true))
    } else if rest.starts_with(['*', '_']) {
        (&rest[..1], InlineStyle::italic())
    } else {
        return None;
    };
    let (inner, consumed) = parse_delimited(rest, marker)?;
    Some((inner, consumed, overlay, false))
}

fn parse_delimited<'a>(input: &'a str, marker: &str) -> Option<(&'a str, usize)> {
    let after_open = input.strip_prefix(marker)?;
    if after_open.is_empty() || after_open.starts_with(' ') {
        return None;
    }
    let close_pos = after_open.find(marker)?;
    if close_pos == 0 {
        return None;
    }
    let inner = &after_open[..close_pos];
    if inner.ends_with(' ') {
        return None;
    }
    Some((inner, marker.len() + close_pos + marker.len()))
}

fn parse_md_link_or_image(input: &str, open_len: usize) -> Option<(&str, &str, usize)> {
    let after_open = input.get(open_len..)?;
    let close_bracket = after_open.find(']')?;
    let label = &after_open[..close_bracket];
    let after_bracket = after_open.get(close_bracket + 1..)?;
    let after_paren = after_bracket.strip_prefix('(')?;
    let close_paren = after_paren.find(')')?;
    let target = after_paren[..close_paren].trim();
    if target.is_empty()
        || target
            .get(..11)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("javascript:"))
    {
        return None;
    }
    let consumed = open_len + close_bracket + 1 + 1 + close_paren + 1;
    Some((label, target, consumed))
}

fn parse_inline_html_tag(input: &str) -> Option<(&str, usize, InlineStyle)> {
    for (open, close, overlay) in [
        (
            "<u>",
            "</u>",
            InlineStyle::default().with_underline(UnderlineKind::Solid),
        ),
        (
            "<sup>",
            "</sup>",
            InlineStyle::default().with_baseline_shift(BaselineShift::Superscript),
        ),
        (
            "<sub>",
            "</sub>",
            InlineStyle::default().with_baseline_shift(BaselineShift::Subscript),
        ),
    ] {
        if let Some(after_open) = input.strip_prefix(open)
            && let Some(close_pos) = after_open.find(close)
        {
            return Some((
                &after_open[..close_pos],
                open.len() + close_pos + close.len(),
                overlay,
            ));
        }
    }
    let _ = ChipKind::Person;
    None
}
