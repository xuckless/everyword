//! Pure strictly-typed document model, declarative style system, and predictable image placement
//! for `everyword`. No UI or filesystem I/O belongs in this crate.

pub mod document;
pub mod history;
pub mod image;
pub mod style;

pub use document::{
    Block, BlockId, BlockKind, CodeBlock, DocPos, Document, FormatFlag, HeaderFooter, ImageBlock,
    InlineRun, Margins, PageSetup, TemplateKind, TextFormat, ThreeColumnBand,
};
pub use history::EditHistory;
pub use image::{FitOutcome, ImageDimensions, SpaceBudget, check_image_fit};
pub use style::{
    AutoNumbering, BlockDecoration, FontWeight, NumberingFormat, StyleDef, StyleId, StyleSet,
    TextAlign,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("unknown style id: {0}")]
    UnknownStyle(String),
    #[error("cannot delete built-in style: {0}")]
    CannotDeleteBuiltInStyle(String),
    #[error("block not found: {0}")]
    BlockNotFound(u64),
    #[error("image dimensions must be positive, got {width}x{height}")]
    InvalidImageDimensions { width: u32, height: u32 },
}
