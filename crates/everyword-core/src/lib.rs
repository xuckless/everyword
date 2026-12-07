//! Pure strictly-typed document model, declarative style system, syntax highlighter, and
//! predictable image placement for `everyword`. No UI or filesystem I/O belongs in this crate.

pub mod document;
pub mod history;
pub mod image;
pub mod style;
pub mod syntax;

pub use document::{
    Block, BlockId, BlockKind, CodeBlock, DocPos, Document, FormatFlag, HeaderFooter, ImageBlock,
    InlineRun, Margins, PageSetup, TableBlock, TemplateKind, TextFormat, ThreeColumnBand,
    next_word_boundary, prev_word_boundary,
};
pub use history::EditHistory;
pub use image::{
    FitOutcome, ImageDimensions, ImageStagingEvent, ImageStagingState, ImageVisualKind,
    SpaceBudget, check_image_fit, transition_image_staging,
};
pub use style::{
    AutoNumbering, BlockDecoration, CharacterStyle, FontWeight, ListKind, NumberingFormat,
    StyleDef, StyleId, StyleSet, TextAlign,
};
pub use syntax::{SyntaxKind, highlight_code_line};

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
