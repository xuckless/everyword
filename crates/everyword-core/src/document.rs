//! Strictly-typed document model with Apple Pages-style 3-column headers/footers,
//! styled blocks, and in-house rich blocks (including CodeBlock and ImageBlock).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::image::ImageDimensions;
use crate::style::{StyleId, StyleSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BlockId(pub u64);

/// Physical page dimensions and margins in typographic points (72 pt = 1 inch).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageSetup {
    pub width_pt: f32,
    pub height_pt: f32,
    pub margins: Margins,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub top_pt: f32,
    pub right_pt: f32,
    pub bottom_pt: f32,
    pub left_pt: f32,
}

impl PageSetup {
    /// Standard US Letter (8.5 x 11 in) with 1-inch margins.
    pub const US_LETTER: Self = Self {
        width_pt: 612.0,
        height_pt: 792.0,
        margins: Margins {
            top_pt: 72.0,
            right_pt: 72.0,
            bottom_pt: 72.0,
            left_pt: 72.0,
        },
    };

    /// Standard A4 (210 x 297 mm) with 1-inch margins.
    pub const A4: Self = Self {
        width_pt: 595.28,
        height_pt: 841.89,
        margins: Margins {
            top_pt: 72.0,
            right_pt: 72.0,
            bottom_pt: 72.0,
            left_pt: 72.0,
        },
    };

    pub fn content_width_pt(&self) -> f32 {
        (self.width_pt - self.margins.left_pt - self.margins.right_pt).max(0.0)
    }

    pub fn content_height_pt(&self) -> f32 {
        (self.height_pt - self.margins.top_pt - self.margins.bottom_pt).max(0.0)
    }
}

/// Apple Pages-style 3-column band used for both top header and bottom footer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreeColumnBand {
    pub left: String,
    pub center: String,
    pub right: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderFooter {
    pub header: ThreeColumnBand,
    pub footer: ThreeColumnBand,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFormat {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub inline_code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineRun {
    pub text: String,
    pub format: TextFormat,
}

impl InlineRun {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            format: TextFormat::default(),
        }
    }
}

/// In-house first-class Code Block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeBlock {
    pub language: String,
    pub source: String,
    pub show_line_numbers: bool,
}

/// Explicitly sized image block placed only after passing fit validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageBlock {
    pub asset_id: String,
    pub alt_text: String,
    pub intrinsic: ImageDimensions,
    pub display_width_pt: f32,
    pub display_height_pt: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BlockKind {
    Paragraph { runs: Vec<InlineRun> },
    Code(CodeBlock),
    Image(ImageBlock),
    Divider,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: BlockId,
    pub style: StyleId,
    pub kind: BlockKind,
}

impl Block {
    pub fn plain_text(&self) -> String {
        match &self.kind {
            BlockKind::Paragraph { runs } => runs.iter().map(|r| r.text.as_str()).collect(),
            BlockKind::Code(code) => code.source.clone(),
            BlockKind::Image(img) => img.alt_text.clone(),
            BlockKind::Divider => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub page_setup: PageSetup,
    pub header_footer: HeaderFooter,
    pub styles: StyleSet,
    pub blocks: Vec<Block>,
    next_block_id: u64,
}

impl Document {
    pub fn new(id: impl Into<String>, title: impl Into<String>, styles: StyleSet) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            page_setup: PageSetup::US_LETTER,
            header_footer: HeaderFooter::default(),
            styles,
            blocks: Vec::new(),
            next_block_id: 1,
        }
    }

    /// Creates a starter document demonstrating 3-column headers/footers, custom Q&A styles,
    /// and an in-house code block.
    pub fn sample_assignment() -> Self {
        let mut doc = Self::new(
            "welcome-assignment",
            "CS 101 — Assignment 1",
            StyleSet::assignment_qa_preset(),
        );
        doc.header_footer = HeaderFooter {
            header: ThreeColumnBand {
                left: "CS 101".to_string(),
                center: "Assignment 1".to_string(),
                right: "Fall 2026".to_string(),
            },
            footer: ThreeColumnBand {
                left: "everyword".to_string(),
                center: "Page 1 of 1".to_string(),
                right: "Auto-saved".to_string(),
            },
        };

        let _ = doc.push_paragraph("title", "Data Structures & Algorithms");
        let _ = doc.push_paragraph(
            "question",
            "Explain why an explicit state enum prevents invalid UI states.",
        );
        let _ = doc.push_paragraph(
            "answer",
            "With one enum per lifecycle, mutually exclusive states cannot coexist, and exhaustive matching forces every transition to be handled.",
        );
        let _ = doc.push_paragraph("question", "Write a minimal Rust state transition signature.");
        let _ = doc.push_code_block(
            "rust",
            "pub fn transition(state: SaveState, event: SaveEvent) -> SaveState { ... }",
            true,
        );
        doc
    }

    pub fn push_paragraph(
        &mut self,
        style_id: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<BlockId, CoreError> {
        let style = StyleId::new(style_id);
        if self.styles.get(&style).is_none() {
            return Err(CoreError::UnknownStyle(style.0));
        }
        let id = self.alloc_block_id();
        self.blocks.push(Block {
            id,
            style,
            kind: BlockKind::Paragraph {
                runs: vec![InlineRun::plain(text)],
            },
        });
        Ok(id)
    }

    pub fn push_code_block(
        &mut self,
        language: impl Into<String>,
        source: impl Into<String>,
        show_line_numbers: bool,
    ) -> Result<BlockId, CoreError> {
        let style = StyleId::new("code");
        if self.styles.get(&style).is_none() {
            return Err(CoreError::UnknownStyle(style.0));
        }
        let id = self.alloc_block_id();
        self.blocks.push(Block {
            id,
            style,
            kind: BlockKind::Code(CodeBlock {
                language: language.into(),
                source: source.into(),
                show_line_numbers,
            }),
        });
        Ok(id)
    }

    /// Inserts a new empty paragraph after `after_id` using that block style's `next_style` flow rule.
    pub fn insert_next_block_after(&mut self, after_id: BlockId) -> Result<BlockId, CoreError> {
        let index = self
            .blocks
            .iter()
            .position(|b| b.id == after_id)
            .ok_or(CoreError::BlockNotFound(after_id.0))?;
        let current_style = self.blocks[index].style.clone();
        let next_style = self.styles.next_style_for(&current_style)?;
        let id = self.alloc_block_id();
        self.blocks.insert(
            index + 1,
            Block {
                id,
                style: next_style,
                kind: BlockKind::Paragraph {
                    runs: vec![InlineRun::plain("")],
                },
            },
        );
        Ok(id)
    }

    /// Computes formatted auto-numbering prefixes (e.g. `"Q1. "`, `"Q2. "`) for every block in order.
    pub fn resolved_prefixes(&self) -> Vec<Option<String>> {
        let mut counters: BTreeMap<&str, u32> = BTreeMap::new();
        self.blocks
            .iter()
            .map(|block| {
                let def = self.styles.get(&block.style)?;
                let rule = def.numbering.as_ref()?;
                let count = counters.entry(rule.counter.as_str()).or_insert(0);
                *count += 1;
                Some(rule.format_label(*count))
            })
            .collect()
    }

    fn alloc_block_id(&mut self) -> BlockId {
        let id = BlockId(self.next_block_id);
        self.next_block_id += 1;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_assignment_resolves_question_numbering_and_flow() {
        let mut doc = Document::sample_assignment();
        let prefixes = doc.resolved_prefixes();
        assert_eq!(
            prefixes,
            vec![
                None,
                Some("Q1. ".to_string()),
                None,
                Some("Q2. ".to_string()),
                None,
            ]
        );

        let first_question_id = doc.blocks[1].id;
        let inserted = doc.insert_next_block_after(first_question_id);
        assert!(inserted.is_ok());
        assert_eq!(doc.blocks[2].style, StyleId::new("answer"));
    }

    #[test]
    fn rejecting_unknown_style_preserves_document() {
        let mut doc = Document::new("d1", "Test", StyleSet::default_presets());
        let err = doc.push_paragraph("nonexistent", "hello");
        assert_eq!(err, Err(CoreError::UnknownStyle("nonexistent".to_string())));
        assert!(doc.blocks.is_empty());
    }
}
