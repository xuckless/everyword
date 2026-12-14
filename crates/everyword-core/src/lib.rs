//! Pure strictly-typed document model, declarative style system, syntax highlighter, and
//! predictable image placement for `everyword`. No UI or filesystem I/O belongs in this crate.

pub mod document;
pub mod editing;
pub mod export;
pub mod history;
pub mod image;
pub mod interop;
pub mod language;
pub mod search;
pub mod style;
pub mod syntax;

pub use document::{
    Block, BlockId, BlockKind, ChecklistBlock, ChecklistItem, CodeBlock, DocPos, Document, FormatFlag,
    HeaderFooter, ImageBlock, BAND_FIELDS, InlineRun, Margins, MathBlock, PageSetup, TableBlock,
    TemplateKind, TextFormat, ThreeColumnBand, TocBlock, TocEntry, UrlSpan, find_urls, looks_like_url, next_word_boundary,
    prev_word_boundary,
};
pub use editing::{DeleteUnit, next_char_boundary, prev_char_boundary};
pub use export::ExportFormat;
pub use history::{EditGroup, EditHistory};
pub use interop::{export_docx, export_pdf, extract_pages_text, import_docx, import_html, import_pages, import_pdf};
pub use language::{
    Capability, DiagnosticKind, EngineKind, LanguageError, ModelPackEvent, ModelPackId, ModelPackSpec,
    ModelPackState, MODEL_PACKS, NativeSupport, NATIVE_SUPPORT, Platform, RuleGrammarEngine, SpeechEvent,
    SpeechState, TextDiagnostic, GrammarEngine, GecEdit, PackFile, SttEngine, TtsEngine, apply_diagnostic,
    apply_gec_edits, apply_gec_label, model_pack_spec, native_support, split_sentences, transition_model_pack,
    transition_speech,
};
pub use image::{
    FitOutcome, ImageCrop, ImageDimensions, ImageStagingEvent, ImageStagingState, ImageVisualKind,
    SpaceBudget, check_image_fit, sniff_image, transition_image_staging,
};
pub use style::{
    AutoNumbering, BlockDecoration, CharacterStyle, FontWeight, ListKind, NumberingFormat,
    StyleDef, StyleId, StyleSet, TextAlign,
};
pub use search::{FindMatch, FindOptions, find_all, replace_all, replace_match};
pub use syntax::{SyntaxKind, highlight_code_line, highlight_code_line_for};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("invalid document: {0}")]
    InvalidDocument(&'static str),
    #[error("unknown style id: {0}")]
    UnknownStyle(String),
    #[error("cannot delete built-in style: {0}")]
    CannotDeleteBuiltInStyle(String),
    #[error("block not found: {0}")]
    BlockNotFound(u64),
    #[error("image dimensions must be positive, got {width}x{height}")]
    InvalidImageDimensions { width: u32, height: u32 },
}
