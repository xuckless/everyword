//! Strictly-typed document model with Apple Pages-style 3-column headers/footers,
//! styled blocks, and in-house rich blocks (including CodeBlock and ImageBlock).

use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::image::ImageDimensions;
use crate::style::{StyleId, StyleSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BlockId(pub u64);

/// Continuous caret/selection coordinate across the whole document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocPos {
    pub block_idx: usize,
    pub offset: usize,
}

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

/// Inline formatting toggle target for `Document::toggle_inline_format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatFlag {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    InlineCode,
}

impl TextFormat {
    pub fn has(self, flag: FormatFlag) -> bool {
        match flag {
            FormatFlag::Bold => self.bold,
            FormatFlag::Italic => self.italic,
            FormatFlag::Underline => self.underline,
            FormatFlag::Strikethrough => self.strikethrough,
            FormatFlag::InlineCode => self.inline_code,
        }
    }

    pub fn set(&mut self, flag: FormatFlag, value: bool) {
        match flag {
            FormatFlag::Bold => self.bold = value,
            FormatFlag::Italic => self.italic = value,
            FormatFlag::Underline => self.underline = value,
            FormatFlag::Strikethrough => self.strikethrough = value,
            FormatFlag::InlineCode => self.inline_code = value,
        }
    }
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

/// Built-in starter templates sharing the same strictly-typed `Document` & `StyleSet` engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemplateKind {
    AssignmentQa,
    TechnicalSpec,
    Essay,
    MeetingNotes,
}

impl TemplateKind {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::AssignmentQa, "Assignment Q&A"),
        (Self::TechnicalSpec, "Technical Spec"),
        (Self::Essay, "Essay"),
        (Self::MeetingNotes, "Meeting Notes"),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AssignmentQa => "Assignment Q&A",
            Self::TechnicalSpec => "Technical Spec",
            Self::Essay => "Essay",
            Self::MeetingNotes => "Meeting Notes",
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

    /// Builds a starter document from a named template.
    pub fn from_template(template: TemplateKind) -> Self {
        match template {
            TemplateKind::AssignmentQa => Self::sample_assignment(),
            TemplateKind::TechnicalSpec => {
                let mut doc = Self::new(
                    "tech-spec",
                    "Architecture RFC — Storage Engine",
                    StyleSet::technical_spec_preset(),
                );
                doc.header_footer = HeaderFooter {
                    header: ThreeColumnBand {
                        left: "RFC-001".to_string(),
                        center: "Storage Engine".to_string(),
                        right: "Draft".to_string(),
                    },
                    footer: ThreeColumnBand {
                        left: "everyword".to_string(),
                        center: "Page 1 of 1".to_string(),
                        right: "Internal".to_string(),
                    },
                };
                let _ = doc.push_paragraph("title", "Local-First Vault Architecture");
                let _ = doc.push_paragraph("heading-1", "1. Overview");
                let _ = doc.push_paragraph(
                    "callout",
                    "Every edit is persisted atomically — users never lose work on crash.",
                );
                let _ = doc.push_paragraph("step", "Serialize the strictly-typed Document tree.");
                let _ = doc.push_paragraph("step", "Write to a temp file and atomically rename.");
                doc
            }
            TemplateKind::Essay => {
                let mut doc = Self::new("essay", "Untitled Essay", StyleSet::default_presets());
                doc.header_footer = HeaderFooter {
                    header: ThreeColumnBand {
                        left: "Author".to_string(),
                        center: "Essay Title".to_string(),
                        right: "2026".to_string(),
                    },
                    footer: ThreeColumnBand {
                        left: String::new(),
                        center: "Page 1".to_string(),
                        right: String::new(),
                    },
                };
                let _ = doc.push_paragraph("title", "On Structured Writing");
                let _ = doc.push_paragraph("heading-1", "Introduction");
                let _ = doc.push_paragraph(
                    "body",
                    "Typed styles separate meaning from formatting so documents stay consistent from first draft to final export.",
                );
                let _ = doc.push_paragraph(
                    "quote",
                    "Simplicity is about subtracting the obvious and adding the meaningful.",
                );
                doc
            }
            TemplateKind::MeetingNotes => {
                let mut doc = Self::new(
                    "meeting-notes",
                    "Weekly Product Sync",
                    StyleSet::meeting_notes_preset(),
                );
                doc.header_footer = HeaderFooter {
                    header: ThreeColumnBand {
                        left: "Product Sync".to_string(),
                        center: "everyword".to_string(),
                        right: "Dec 4, 2026".to_string(),
                    },
                    footer: ThreeColumnBand {
                        left: "Notes".to_string(),
                        center: "Page 1".to_string(),
                        right: "Auto-saved".to_string(),
                    },
                };
                let _ = doc.push_paragraph("title", "Weekly Product Sync");
                let _ = doc.push_paragraph("heading-1", "Action Items");
                let _ = doc.push_paragraph("action-item", "Finalize Style Studio inspector controls.");
                let _ = doc.push_paragraph("action-item", "Add scoped counter resets under Heading 1.");
                doc
            }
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

    /// Reassigns `block_id` to `style_id` after verifying `style_id` exists in the document's StyleSet.
    pub fn set_block_style(
        &mut self,
        block_id: BlockId,
        style_id: StyleId,
    ) -> Result<(), CoreError> {
        if self.styles.get(&style_id).is_none() {
            return Err(CoreError::UnknownStyle(style_id.0));
        }
        let block = self
            .blocks
            .iter_mut()
            .find(|b| b.id == block_id)
            .ok_or(CoreError::BlockNotFound(block_id.0))?;
        block.style = style_id;
        Ok(())
    }

    /// Replaces the plain text content of a paragraph or code block.
    pub fn set_block_text(
        &mut self,
        block_id: BlockId,
        text: impl Into<String>,
    ) -> Result<(), CoreError> {
        let block = self
            .blocks
            .iter_mut()
            .find(|b| b.id == block_id)
            .ok_or(CoreError::BlockNotFound(block_id.0))?;
        let text = text.into();
        match &mut block.kind {
            BlockKind::Paragraph { runs } => {
                // Preserve uniform inline format if the block already had a single run.
                let format = runs.first().map(|r| r.format).unwrap_or_default();
                *runs = vec![InlineRun { text, format }];
            }
            BlockKind::Code(code) => {
                code.source = text;
            }
            BlockKind::Image(img) => {
                img.alt_text = text;
            }
            BlockKind::Divider => {}
        }
        Ok(())
    }

    /// Splits a paragraph block at `byte_offset` (clamped to UTF-8 char boundary).
    ///
    /// Splitting at the end of a block follows the style's `next_style` rule (e.g., `Question` ->
    /// `Answer`); splitting mid-paragraph preserves the current style on both halves.
    pub fn split_block_at(
        &mut self,
        block_id: BlockId,
        byte_offset: usize,
    ) -> Result<BlockId, CoreError> {
        let index = self
            .blocks
            .iter()
            .position(|b| b.id == block_id)
            .ok_or(CoreError::BlockNotFound(block_id.0))?;
        let current_style = self.blocks[index].style.clone();

        let (left_runs, right_runs, split_at_end) = match &self.blocks[index].kind {
            BlockKind::Paragraph { runs } => {
                let total_len: usize = runs.iter().map(|r| r.text.len()).sum();
                let clamped = byte_offset.min(total_len);
                let (left, right) = split_runs_at(runs, clamped);
                let trailing_empty = right.iter().all(|r| r.text.is_empty());
                (left, right, trailing_empty)
            }
            _ => return self.insert_next_block_after(block_id),
        };

        let next_style = if split_at_end {
            self.styles.next_style_for(&current_style)?
        } else {
            current_style
        };

        self.blocks[index].kind = BlockKind::Paragraph { runs: left_runs };
        let new_id = self.alloc_block_id();
        self.blocks.insert(
            index + 1,
            Block {
                id: new_id,
                style: next_style,
                kind: BlockKind::Paragraph { runs: right_runs },
            },
        );
        Ok(new_id)
    }

    /// Merges `block_id` into the end of the preceding paragraph block (called on Backspace at
    /// column 0). Returns `Ok(Some((prev_id, join_byte_offset)))`, or `Ok(None)` if there is no
    /// preceding paragraph block to merge into.
    pub fn merge_with_previous(
        &mut self,
        block_id: BlockId,
    ) -> Result<Option<(BlockId, usize)>, CoreError> {
        let index = self
            .blocks
            .iter()
            .position(|b| b.id == block_id)
            .ok_or(CoreError::BlockNotFound(block_id.0))?;
        if index == 0 {
            return Ok(None);
        }

        let current_runs = match &self.blocks[index].kind {
            BlockKind::Paragraph { runs } => runs.clone(),
            BlockKind::Code(code) if code.source.is_empty() => Vec::new(),
            _ => return Ok(None),
        };

        let prev_id = self.blocks[index - 1].id;
        let join_offset = match &mut self.blocks[index - 1].kind {
            BlockKind::Paragraph { runs } => {
                let offset: usize = runs.iter().map(|r| r.text.len()).sum();
                runs.extend(current_runs);
                *runs = normalize_runs(runs.clone());
                offset
            }
            _ => return Ok(None),
        };

        self.blocks.remove(index);
        Ok(Some((prev_id, join_offset)))
    }

    /// Toggles `flag` across `range` (in UTF-8 byte offsets) inside a paragraph block.
    /// If `range` is empty, toggles the flag across the entire block.
    pub fn toggle_inline_format(
        &mut self,
        block_id: BlockId,
        range: Range<usize>,
        flag: FormatFlag,
    ) -> Result<(), CoreError> {
        let block = self
            .blocks
            .iter_mut()
            .find(|b| b.id == block_id)
            .ok_or(CoreError::BlockNotFound(block_id.0))?;
        let BlockKind::Paragraph { runs } = &mut block.kind else {
            return Ok(());
        };

        let total_len: usize = runs.iter().map(|r| r.text.len()).sum();
        let (start, end) = if range.start >= range.end {
            (0, total_len)
        } else {
            (range.start.min(total_len), range.end.min(total_len))
        };

        let (before, rest) = split_runs_at(runs, start);
        let (mut middle, after) = split_runs_at(&rest, end - start);

        let all_set = middle
            .iter()
            .filter(|r| !r.text.is_empty())
            .all(|r| r.format.has(flag));
        let target_value = !all_set;
        for run in &mut middle {
            run.format.set(flag, target_value);
        }

        let mut combined = before;
        combined.extend(middle);
        combined.extend(after);
        *runs = normalize_runs(combined);
        Ok(())
    }

    /// Replaces `range` (UTF-8 byte offsets) inside a paragraph or code block with `replacement`,
    /// preserving the inline formatting of the run at `range.start`. Returns the new caret offset.
    pub fn replace_range(
        &mut self,
        block_id: BlockId,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<usize, CoreError> {
        let block = self
            .blocks
            .iter_mut()
            .find(|b| b.id == block_id)
            .ok_or(CoreError::BlockNotFound(block_id.0))?;

        match &mut block.kind {
            BlockKind::Paragraph { runs } => {
                let total: usize = runs.iter().map(|r| r.text.len()).sum();
                let start = range.start.min(total);
                let end = range.end.min(total).max(start);

                let (before, rest) = split_runs_at(runs, start);
                let (_removed, after) = split_runs_at(&rest, end - start);

                let active_fmt = before
                    .iter()
                    .rev()
                    .find(|r| !r.text.is_empty())
                    .or_else(|| after.iter().find(|r| !r.text.is_empty()))
                    .map(|r| r.format)
                    .unwrap_or_default();

                let mut combined = before;
                if !replacement.is_empty() {
                    combined.push(InlineRun {
                        text: replacement.to_string(),
                        format: active_fmt,
                    });
                }
                combined.extend(after);
                *runs = normalize_runs(combined);
                Ok(start + replacement.len())
            }
            BlockKind::Code(code) => {
                let start = code.source.floor_char_boundary(range.start.min(code.source.len()));
                let end = code
                    .source
                    .floor_char_boundary(range.end.min(code.source.len()).max(start));
                code.source.replace_range(start..end, replacement);
                Ok(start + replacement.len())
            }
            BlockKind::Image(_) | BlockKind::Divider => Ok(0),
        }
    }

    /// Returns the active [`TextFormat`] at `offset` inside a paragraph block.
    pub fn format_at(&self, block_id: BlockId, offset: usize) -> TextFormat {
        let Some(block) = self.blocks.iter().find(|b| b.id == block_id) else {
            return TextFormat::default();
        };
        let BlockKind::Paragraph { runs } = &block.kind else {
            return TextFormat::default();
        };
        let mut cursor = 0usize;
        for run in runs {
            let end = cursor + run.text.len();
            if offset <= end {
                return run.format;
            }
            cursor = end;
        }
        runs.last().map(|r| r.format).unwrap_or_default()
    }

    /// Returns `(word_count, char_count)` across all text and code blocks in the document.
    pub fn word_and_char_count(&self) -> (usize, usize) {
        let mut words = 0usize;
        let mut chars = 0usize;
        for block in &self.blocks {
            let text = block.plain_text();
            words += text.split_whitespace().count();
            chars += text.chars().count();
        }
        (words, chars)
    }

    /// Extracts plain text across a continuous `[start..end]` document range (paragraphs joined by `\n`).
    pub fn extract_doc_range(&self, a: DocPos, b: DocPos) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if self.blocks.is_empty() || start == end {
            return String::new();
        }
        let max_idx = self.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);

        if s_idx == e_idx {
            let text = self.blocks[s_idx].plain_text();
            let s = text.floor_char_boundary(start.offset.min(text.len()));
            let e = text.floor_char_boundary(end.offset.min(text.len()).max(s));
            return text[s..e].to_string();
        }

        let mut parts = Vec::with_capacity(e_idx - s_idx + 1);
        for (idx, block) in self.blocks.iter().enumerate().take(e_idx + 1).skip(s_idx) {
            let text = block.plain_text();
            if idx == s_idx {
                let s = text.floor_char_boundary(start.offset.min(text.len()));
                parts.push(text[s..].to_string());
            } else if idx == e_idx {
                let e = text.floor_char_boundary(end.offset.min(text.len()));
                parts.push(text[..e].to_string());
            } else {
                parts.push(text);
            }
        }
        parts.join("\n")
    }

    /// Deletes a continuous `[a..b]` range that may span multiple paragraphs, merging the start
    /// and end blocks cleanly. Returns the resulting collapsed caret position.
    pub fn delete_doc_range(&mut self, a: DocPos, b: DocPos) -> DocPos {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if self.blocks.is_empty() || start == end {
            return start;
        }
        let max_idx = self.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);

        if s_idx == e_idx {
            let id = self.blocks[s_idx].id;
            let caret = self
                .replace_range(id, start.offset..end.offset, "")
                .unwrap_or(start.offset);
            return DocPos {
                block_idx: s_idx,
                offset: caret,
            };
        }

        // Keep prefix of start block and suffix of end block, drop everything between.
        let s_id = self.blocks[s_idx].id;
        let s_len = self.blocks[s_idx].plain_text().len();
        let s_off = start.offset.min(s_len);
        let _ = self.replace_range(s_id, s_off..s_len, "");

        let e_id = self.blocks[e_idx].id;
        let e_off = end.offset.min(self.blocks[e_idx].plain_text().len());
        let _ = self.replace_range(e_id, 0..e_off, "");

        // Remove strictly intermediate blocks first.
        if e_idx > s_idx + 1 {
            self.blocks.drain((s_idx + 1)..e_idx);
        }
        // Now the end block sits directly at `s_idx + 1`; merge it into `s_idx`.
        let tail_id = self.blocks[s_idx + 1].id;
        if let Ok(Some((_, join_off))) = self.merge_with_previous(tail_id) {
            DocPos {
                block_idx: s_idx,
                offset: join_off,
            }
        } else {
            DocPos {
                block_idx: s_idx,
                offset: s_off,
            }
        }
    }

    /// Toggles `flag` across a continuous `[a..b]` document range (single or multi-paragraph).
    pub fn toggle_format_doc_range(&mut self, a: DocPos, b: DocPos, flag: FormatFlag) {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if self.blocks.is_empty() {
            return;
        }
        let max_idx = self.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);

        if s_idx == e_idx {
            let id = self.blocks[s_idx].id;
            let _ = self.toggle_inline_format(id, start.offset..end.offset, flag);
            return;
        }

        for idx in s_idx..=e_idx {
            let id = self.blocks[idx].id;
            let len = self.blocks[idx].plain_text().len();
            let range = if idx == s_idx {
                start.offset.min(len)..len
            } else if idx == e_idx {
                0..end.offset.min(len)
            } else {
                0..len
            };
            let _ = self.toggle_inline_format(id, range, flag);
        }
    }

    /// Computes formatted auto-numbering prefixes (e.g. `"Q1. "`, `"Q2. "`) for every block in order,
    /// resetting counters whenever a block matches a rule's `reset_on` style.
    pub fn resolved_prefixes(&self) -> Vec<Option<String>> {
        let mut counters: BTreeMap<String, u32> = BTreeMap::new();
        self.blocks
            .iter()
            .map(|block| {
                // Reset any counter configured to reset on this block's style.
                for style in self.styles.iter() {
                    if let Some(rule) = &style.numbering
                        && rule.reset_on.as_ref() == Some(&block.style)
                    {
                        counters.remove(&rule.counter);
                    }
                }
                let def = self.styles.get(&block.style)?;
                let rule = def.numbering.as_ref()?;
                let count = counters.entry(rule.counter.clone()).or_insert(0);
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

fn split_runs_at(runs: &[InlineRun], offset: usize) -> (Vec<InlineRun>, Vec<InlineRun>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut cursor = 0usize;

    for run in runs {
        let len = run.text.len();
        if cursor + len <= offset {
            left.push(run.clone());
        } else if cursor >= offset {
            right.push(run.clone());
        } else {
            let local = run.text.floor_char_boundary(offset - cursor);
            let (l, r) = run.text.split_at(local);
            if !l.is_empty() {
                left.push(InlineRun {
                    text: l.to_string(),
                    format: run.format,
                });
            }
            if !r.is_empty() {
                right.push(InlineRun {
                    text: r.to_string(),
                    format: run.format,
                });
            }
        }
        cursor += len;
    }

    (normalize_runs(left), normalize_runs(right))
}

fn normalize_runs(runs: Vec<InlineRun>) -> Vec<InlineRun> {
    let mut merged: Vec<InlineRun> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && last.format == run.format
        {
            last.text.push_str(&run.text);
        } else {
            merged.push(run);
        }
    }
    if merged.is_empty() {
        merged.push(InlineRun::plain(""));
    }
    merged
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

    #[test]
    fn scoped_counter_resets_on_heading_1() {
        let mut doc = Document::new("d2", "Scoped", StyleSet::assignment_qa_preset());
        let _ = doc.push_paragraph("heading-1", "Part 1");
        let _ = doc.push_paragraph("question", "First in part 1");
        let _ = doc.push_paragraph("question", "Second in part 1");
        let _ = doc.push_paragraph("heading-1", "Part 2");
        let _ = doc.push_paragraph("question", "First in part 2");

        assert_eq!(
            doc.resolved_prefixes(),
            vec![
                None,
                Some("Q1. ".to_string()),
                Some("Q2. ".to_string()),
                None,
                Some("Q1. ".to_string()),
            ]
        );
    }

    #[test]
    fn all_templates_build_valid_documents() {
        for (kind, _label) in TemplateKind::ALL {
            let doc = Document::from_template(kind);
            assert!(!doc.blocks.is_empty(), "template {kind:?} should have blocks");
            for block in &doc.blocks {
                assert!(
                    doc.styles.get(&block.style).is_some(),
                    "template {kind:?} block references valid style {}",
                    block.style.as_str()
                );
            }
        }
    }

    #[test]
    fn split_and_merge_blocks_preserve_text_and_flow() -> Result<(), CoreError> {
        let mut doc = Document::new("d3", "Edit", StyleSet::assignment_qa_preset());
        let q1 = doc.push_paragraph("question", "Hello world")?;

        // Mid-paragraph split keeps same style on both halves
        let q2 = doc.split_block_at(q1, 6)?;
        assert_eq!(doc.blocks[0].plain_text(), "Hello ");
        assert_eq!(doc.blocks[1].plain_text(), "world");
        assert_eq!(doc.blocks[1].style, StyleId::new("question"));

        // End-of-paragraph split applies next_style flow (question -> answer)
        let a1 = doc.split_block_at(q2, 5)?;
        assert_eq!(doc.blocks[2].style, StyleId::new("answer"));
        assert_eq!(doc.blocks[2].plain_text(), "");

        // Merge q2 back into q1 restores "Hello world" with join offset 6
        let merged = doc.merge_with_previous(q2)?;
        assert_eq!(merged, Some((q1, 6)));
        assert_eq!(doc.blocks[0].plain_text(), "Hello world");
        assert_eq!(doc.blocks[1].id, a1);
        Ok(())
    }

    #[test]
    fn toggle_inline_format_splits_and_coalesces_runs() -> Result<(), CoreError> {
        let mut doc = Document::new("d4", "Format", StyleSet::default_presets());
        let b = doc.push_paragraph("body", "hello bold world")?;

        doc.toggle_inline_format(b, 6..10, FormatFlag::Bold)?;
        let BlockKind::Paragraph { runs } = &doc.blocks[0].kind else {
            return Ok(());
        };
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "hello ");
        assert!(!runs[0].format.bold);
        assert_eq!(runs[1].text, "bold");
        assert!(runs[1].format.bold);
        assert_eq!(runs[2].text, " world");
        assert!(!runs[2].format.bold);

        // Toggling same range again turns Bold off and coalesces back to 1 run
        doc.toggle_inline_format(b, 6..10, FormatFlag::Bold)?;
        let BlockKind::Paragraph { runs } = &doc.blocks[0].kind else {
            return Ok(());
        };
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "hello bold world");
        assert!(!runs[0].format.bold);
        Ok(())
    }

    #[test]
    fn replace_range_preserves_inline_formatting_runs() -> Result<(), CoreError> {
        let mut doc = Document::new("d5", "Replace", StyleSet::default_presets());
        let b = doc.push_paragraph("body", "hello world")?;
        doc.toggle_inline_format(b, 6..11, FormatFlag::Italic)?;

        // Insert inside italic "world" -> stays italic
        let caret = doc.replace_range(b, 11..11, "!")?;
        assert_eq!(caret, 12);
        assert_eq!(doc.blocks[0].plain_text(), "hello world!");
        assert!(doc.format_at(b, 12).italic);
        assert!(!doc.format_at(b, 2).italic);
        Ok(())
    }

    #[test]
    fn cross_paragraph_extract_and_delete_merges_cleanly() -> Result<(), CoreError> {
        let mut doc = Document::new("d6", "Multi", StyleSet::default_presets());
        let _ = doc.push_paragraph("body", "Alpha beta")?;
        let _ = doc.push_paragraph("body", "Middle line")?;
        let _ = doc.push_paragraph("body", "Gamma delta")?;

        let a = DocPos {
            block_idx: 0,
            offset: 6,
        };
        let b = DocPos {
            block_idx: 2,
            offset: 6,
        };
        assert_eq!(doc.extract_doc_range(a, b), "beta\nMiddle line\nGamma ");

        let caret = doc.delete_doc_range(a, b);
        assert_eq!(
            caret,
            DocPos {
                block_idx: 0,
                offset: 6
            }
        );
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].plain_text(), "Alpha delta");
        Ok(())
    }
}
