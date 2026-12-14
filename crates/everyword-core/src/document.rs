//! Strictly-typed document model with Apple Pages-style 3-column headers/footers,
//! continuous character-formatted runs, lists, tables, code blocks, and predictable images.

use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::image::{ImageCrop, ImageDimensions, ImageVisualKind};
use crate::style::{CharacterStyle, ListKind, StyleDef, StyleId, StyleSet, TextAlign};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BlockId(pub u64);

/// Continuous caret/selection coordinate across the whole document (paragraphs, code, and table cells).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DocPos {
    pub block_idx: usize,
    /// Row-major cell index (`row * cols + col`) when inside a `TableBlock`; `0` otherwise.
    pub cell_idx: usize,
    pub offset: usize,
}

impl DocPos {
    pub const fn at(block_idx: usize, offset: usize) -> Self {
        Self {
            block_idx,
            cell_idx: 0,
            offset,
        }
    }

    pub const fn cell(block_idx: usize, cell_idx: usize, offset: usize) -> Self {
        Self {
            block_idx,
            cell_idx,
            offset,
        }
    }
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
    /// Standard US Letter (8.5 x 11 in) with comfortable Pages margins.
    pub const US_LETTER: Self = Self {
        width_pt: 612.0,
        height_pt: 792.0,
        margins: Margins {
            top_pt: 56.0,
            right_pt: 60.0,
            bottom_pt: 56.0,
            left_pt: 60.0,
        },
    };

    /// Standard A4 (210 x 297 mm).
    pub const A4: Self = Self {
        width_pt: 595.28,
        height_pt: 841.89,
        margins: Margins {
            top_pt: 56.0,
            right_pt: 56.0,
            bottom_pt: 56.0,
            left_pt: 56.0,
        },
    };

    pub fn content_width_pt(&self) -> f32 {
        (self.width_pt - self.margins.left_pt - self.margins.right_pt).max(80.0)
    }

    pub fn content_height_pt(&self) -> f32 {
        (self.height_pt - self.margins.top_pt - self.margins.bottom_pt).max(120.0)
    }

    /// Whether the paper is wider than it is tall.
    pub fn is_landscape(&self) -> bool {
        self.width_pt > self.height_pt
    }

    /// The same paper (and margins) in the requested orientation: only a wrong-orientation page
    /// swaps its width and height, so choosing the current one is a no-op.
    pub fn oriented(mut self, landscape: bool) -> Self {
        if self.is_landscape() != landscape {
            std::mem::swap(&mut self.width_pt, &mut self.height_pt);
        }
        self
    }
}

/// Apple Pages-style 3-column band used for both top header and bottom footer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreeColumnBand {
    pub left: String,
    pub center: String,
    pub right: String,
}

/// Header/footer field tokens a user can type into any band cell, in the order they are resolved.
pub const BAND_FIELDS: [(&str, &str); 3] = [
    ("{page}", "Page number"),
    ("{total}", "Page count"),
    ("{title}", "Document title"),
];

impl ThreeColumnBand {
    /// Substitutes every [`BAND_FIELDS`] token for the 1-based `page_num`; other text is kept verbatim.
    pub fn resolved_cells(&self, page_num: usize, total_pages: usize, title: &str) -> [String; 3] {
        let values = [page_num.to_string(), total_pages.to_string(), title.to_string()];
        let fmt = |raw: &str| -> String {
            BAND_FIELDS
                .iter()
                .zip(&values)
                .fold(raw.to_string(), |text, ((token, _), value)| text.replace(token, value))
        };
        [fmt(&self.left), fmt(&self.center), fmt(&self.right)]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderFooter {
    pub header: ThreeColumnBand,
    pub footer: ThreeColumnBand,
}

/// Rich character-level formatting and optional span overrides.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextFormat {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub inline_code: bool,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_size_pt: Option<f32>,
    #[serde(default)]
    pub text_rgb: Option<u32>,
    /// Optional 0xRRGGBB marker highlight painted behind the glyphs.
    #[serde(default)]
    pub highlight_rgb: Option<u32>,
    /// Hyperlink target (`https://…`, `mailto:…`) when this span is a link; the display
    /// text stays the run text, exactly like Pages/Docs.
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub char_style: CharacterStyle,
}

/// Inline formatting toggle target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatFlag {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    InlineCode,
}

/// Character styles that imply a flag: a run styled `Strong` reads as bold, so un-bolding it must
/// also drop the character style. Add a row here when a new character style implies a flag.
const CHAR_STYLE_FLAGS: [(CharacterStyle, FormatFlag); 3] = [
    (CharacterStyle::Strong, FormatFlag::Bold),
    (CharacterStyle::Emphasis, FormatFlag::Italic),
    (CharacterStyle::Code, FormatFlag::InlineCode),
];

impl TextFormat {
    fn flag_mut(&mut self, flag: FormatFlag) -> &mut bool {
        match flag {
            FormatFlag::Bold => &mut self.bold,
            FormatFlag::Italic => &mut self.italic,
            FormatFlag::Underline => &mut self.underline,
            FormatFlag::Strikethrough => &mut self.strikethrough,
            FormatFlag::InlineCode => &mut self.inline_code,
        }
    }

    fn implied_by_char_style(&self, flag: FormatFlag) -> bool {
        CHAR_STYLE_FLAGS.contains(&(self.char_style, flag))
    }

    pub fn has(&self, flag: FormatFlag) -> bool {
        let own = match flag {
            FormatFlag::Bold => self.bold,
            FormatFlag::Italic => self.italic,
            FormatFlag::Underline => self.underline,
            FormatFlag::Strikethrough => self.strikethrough,
            FormatFlag::InlineCode => self.inline_code,
        };
        own || self.implied_by_char_style(flag)
    }

    pub fn set(&mut self, flag: FormatFlag, value: bool) {
        *self.flag_mut(flag) = value;
        if !value && self.implied_by_char_style(flag) {
            self.char_style = CharacterStyle::None;
        }
    }

    pub fn toggle(&mut self, flag: FormatFlag) {
        let next = !self.has(flag);
        self.set(flag, next);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// In-house structured Table Block with editable cells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableBlock {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Vec<String>>,
    pub header_row: bool,
}

impl TableBlock {
    pub fn new(rows: usize, cols: usize, header_row: bool) -> Self {
        let r = rows.max(1);
        let c = cols.max(1);
        let mut cells = vec![vec![String::new(); c]; r];
        if header_row {
            for (idx, cell) in cells[0].iter_mut().enumerate() {
                *cell = format!("Column {}", idx + 1);
            }
        }
        Self {
            rows: r,
            cols: c,
            cells,
            header_row,
        }
    }

    pub fn cell_count(&self) -> usize {
        self.rows * self.cols
    }

    pub fn coords(&self, cell_idx: usize) -> (usize, usize) {
        let cols = self.cols.max(1);
        let clamped = cell_idx.min(self.cell_count().saturating_sub(1));
        (clamped / cols, clamped % cols)
    }

    pub fn cell_text(&self, cell_idx: usize) -> &str {
        let (r, c) = self.coords(cell_idx);
        self.cells
            .get(r)
            .and_then(|row| row.get(c))
            .map_or("", String::as_str)
    }

    pub fn cell_text_mut(&mut self, cell_idx: usize) -> Option<&mut String> {
        let (r, c) = self.coords(cell_idx);
        self.cells.get_mut(r).and_then(|row| row.get_mut(c))
    }

    pub fn add_row(&mut self) {
        self.rows += 1;
        self.cells.push(vec![String::new(); self.cols]);
    }

    pub fn remove_row(&mut self) {
        if self.rows > 1 {
            self.rows -= 1;
            self.cells.pop();
        }
    }

    pub fn add_col(&mut self) {
        self.cols += 1;
        for (r, row) in self.cells.iter_mut().enumerate() {
            row.push(if r == 0 && self.header_row {
                format!("Column {}", self.cols)
            } else {
                String::new()
            });
        }
    }

    pub fn remove_col(&mut self) {
        if self.cols > 1 {
            self.cols -= 1;
            for row in &mut self.cells {
                row.pop();
            }
        }
    }
}

/// One checklist entry: text to type in, and whether it is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub text: String,
    pub done: bool,
}

impl ChecklistItem {
    pub fn new(text: impl Into<String>, done: bool) -> Self {
        Self { text: text.into(), done }
    }
}

/// In-house checklist block: ordered items the user can tick off, typed like a table's cells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistBlock {
    pub items: Vec<ChecklistItem>,
}

impl ChecklistBlock {
    /// The block's editable text: item texts joined by newlines (their done flags are not text).
    pub fn joined_text(items: &[ChecklistItem]) -> String {
        items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    /// Rebuilds items from edited joined text, keeping each old item's done flag by position:
    /// typing never unticks, a split-off tail starts unticked at the next old slot's flag only
    /// when that slot still exists. Text a user typed is never lost to a flag shuffle.
    pub fn from_joined(old: &[ChecklistItem], joined: &str) -> Vec<ChecklistItem> {
        joined
            .split('\n')
            .enumerate()
            .map(|(i, text)| ChecklistItem {
                text: text.to_string(),
                done: old.get(i).is_some_and(|item| item.done),
            })
            .collect()
    }

    /// Item index containing byte `offset` in the joined text (the newline after an item
    /// belongs to that item, so the caret at the start of the next line is in the next item).
    pub fn item_at_offset(items: &[ChecklistItem], offset: usize) -> usize {
        let mut start = 0usize;
        for (i, item) in items.iter().enumerate() {
            let end = start + item.text.len();
            if offset <= end {
                return i;
            }
            start = end + 1;
        }
        items.len().saturating_sub(1)
    }

    /// Marker drawn for `item_idx` (`☑  ` done, `☐  ` open), as plain text for every renderer.
    pub fn marker(items: &[ChecklistItem], item_idx: usize) -> &'static str {
        if items.get(item_idx).is_some_and(|i| i.done) { "☑  " } else { "☐  " }
    }
}

/// In-house math/equation block: a LaTeX-flavoured source string, rendered centred on its own
/// lines. No equation layout engine: the source *is* the content, `display` only centres it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MathBlock {
    pub source: String,
    pub display: bool,
}

/// A generated table of contents: stores only its options, never its entries — they are
/// derived from the document's headings on every render (like auto-numbering prefixes),
/// so it can never go stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TocBlock {
    /// Deepest outline level to include (1 = Heading 1 only).
    #[serde(default = "default_toc_max_level")]
    pub max_level: u8,
    /// Show each entry's page number (renderers without pagination omit it).
    #[serde(default = "default_toc_pages")]
    pub show_page_numbers: bool,
}

fn default_toc_max_level() -> u8 {
    3
}

fn default_toc_pages() -> bool {
    true
}

impl Default for TocBlock {
    fn default() -> Self {
        Self { max_level: default_toc_max_level(), show_page_numbers: true }
    }
}

/// One derived table-of-contents line: a heading's text and where it landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub block_idx: usize,
    pub block_id: BlockId,
    pub level: u8,
    pub text: String,
    /// 0-based page index when the renderer paginates, else `None`.
    pub page: Option<usize>,
}

impl TocEntry {
    /// The rendered line: level indent, heading text, and the 1-based page number when
    /// the ToC shows numbers and this renderer paginates.
    pub fn line(&self, show_page_numbers: bool) -> String {
        let indent = "   ".repeat(usize::from(self.level.saturating_sub(1)));
        match (show_page_numbers, self.page) {
            (true, Some(page)) => format!("{indent}{} {}", self.text, page + 1),
            _ => format!("{indent}{}", self.text),
        }
    }
}

/// Explicitly sized image block placed only after passing fit validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageBlock {
    pub asset_id: String,
    pub alt_text: String,
    pub intrinsic: ImageDimensions,
    pub display_width_pt: f32,
    pub display_height_pt: f32,
    #[serde(default)]
    pub visual: ImageVisualKind,
    #[serde(default)]
    pub align: TextAlign,
    /// Visible fraction of the source (crop rect in 0..1 fractions; full frame by default).
    #[serde(default)]
    pub crop: ImageCrop,
    /// Starts at the top of a fresh page (the staging panel's "Move to next page").
    #[serde(default)]
    pub page_break_before: bool,
    /// Real imported image bytes (PNG/JPEG/GIF/BMP/WebP as sniffed), empty for built-in figures.
    #[serde(default)]
    pub asset_bytes: Vec<u8>,
    /// Sniffed format name for `asset_bytes` (`"png"`, `"jpeg"`, …), empty for built-in figures.
    #[serde(default)]
    pub asset_format: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BlockKind {
    Paragraph {
        runs: Vec<InlineRun>,
        #[serde(default)]
        list_override: Option<ListKind>,
        #[serde(default)]
        indent_level: u8,
        #[serde(default)]
        align_override: Option<TextAlign>,
        #[serde(default)]
        page_break_before: bool,
    },
    Code(CodeBlock),
    Table(TableBlock),
    Image(ImageBlock),
    Divider,
    Checklist(ChecklistBlock),
    Math(MathBlock),
    TableOfContents(TocBlock),
}

impl BlockKind {
    /// A plain, unstyled-override paragraph holding `text`.
    pub fn paragraph(text: impl Into<String>) -> Self {
        Self::Paragraph {
            runs: vec![InlineRun::plain(text)],
            list_override: None,
            indent_level: 0,
            align_override: None,
            page_break_before: false,
        }
    }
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
            BlockKind::Paragraph { runs, .. } => runs.iter().map(|r| r.text.as_str()).collect(),
            BlockKind::Code(code) => code.source.clone(),
            BlockKind::Table(table) => table
                .cells
                .iter()
                .map(|row| row.join("\t"))
                .collect::<Vec<_>>()
                .join("\n"),
            BlockKind::Image(img) => img.alt_text.clone(),
            BlockKind::Divider => String::new(),
            BlockKind::Checklist(list) => ChecklistBlock::joined_text(&list.items),
            BlockKind::Math(math) => math.source.clone(),
            // Entries are derived at the document level (`toc_entries`); a lone block has none.
            BlockKind::TableOfContents(_) => String::new(),
        }
    }

    pub fn cell_text(&self, cell_idx: usize) -> String {
        match &self.kind {
            BlockKind::Table(table) => table.cell_text(cell_idx).to_string(),
            _ => self.plain_text(),
        }
    }

    /// How many text units this block has: a table's cells, one for everything else.
    pub fn cell_text_count(&self) -> usize {
        match &self.kind {
            BlockKind::Table(table) => table.cell_count().max(1),
            _ => 1,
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
    /// The vault revision this copy was last synced at (0 = never saved): bumped by the vault on
    /// every successful save, and checked before the next one so two copies of the same document
    /// cannot silently overwrite each other (see `everyword-store`).
    #[serde(default)]
    pub saved_revision: u64,
    /// Vault-browser tags (free-form labels, kept trimmed and deduplicated by the browser).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Vault-browser folder name; empty is the vault root.
    #[serde(default)]
    pub folder: String,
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
            saved_revision: 0,
            tags: Vec::new(),
            folder: String::new(),
            next_block_id: 1,
        }
    }

    /// Checks structural invariants required by the editor when reopening serialized data.
    pub fn validate_for_editing(&self) -> Result<(), CoreError> {
        if self.blocks.is_empty() {
            return Err(CoreError::InvalidDocument(
                "The document has no editable blocks",
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for block in &self.blocks {
            if !ids.insert(block.id)
                || block.id.0 >= self.next_block_id
                || self.next_block_id == u64::MAX
            {
                return Err(CoreError::InvalidDocument("Invalid block identifiers"));
            }
            if let BlockKind::Table(t) = &block.kind
                && (t.rows == 0
                    || t.cols == 0
                    || t.cells.len() != t.rows
                    || t.cells.iter().any(|row| row.len() != t.cols))
            {
                return Err(CoreError::InvalidDocument(
                    "Table dimensions do not match its cells",
                ));
            }
            if let BlockKind::Image(img) = &block.kind
                && (img.intrinsic.width_px == 0
                    || img.intrinsic.height_px == 0
                    || !img.display_width_pt.is_finite()
                    || !img.display_height_pt.is_finite()
                    || img.display_width_pt <= 0.0
                    || img.display_height_pt <= 0.0
                    || img.crop.clamped() != img.crop)
            {
                return Err(CoreError::InvalidDocument("Invalid image dimensions"));
            }
            if let BlockKind::Checklist(list) = &block.kind
                && list.items.is_empty()
            {
                return Err(CoreError::InvalidDocument("Checklist has no items"));
            }
        }
        Ok(())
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
                        right: "Page {page}".to_string(),
                    },
                    footer: ThreeColumnBand {
                        left: "everyword".to_string(),
                        center: String::new(),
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
                let mut doc = Self::new("essay", "Untitled Document", StyleSet::default_presets());
                doc.header_footer = HeaderFooter {
                    header: ThreeColumnBand {
                        left: "Author".to_string(),
                        center: "{title}".to_string(),
                        right: "Page {page}".to_string(),
                    },
                    footer: ThreeColumnBand {
                        left: "everyword".to_string(),
                        center: String::new(),
                        right: "Page {page} of {total}".to_string(),
                    },
                };
                let _ = doc.push_paragraph("title", "On Structured Writing");
                let _ = doc.push_paragraph("heading-1", "Introduction");
                let _ = doc.push_paragraph(
                    "body",
                    "Typed styles separate meaning from presentation so every document stays predictable from first sentence to final print.",
                );
                let _ = doc.push_paragraph(
                    "body",
                    "Move freely across lines, paragraphs, lists, tables, and pages just like a classic word processor — with none of the fragility.",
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
                        right: "Page {page}".to_string(),
                    },
                    footer: ThreeColumnBand {
                        left: "Notes".to_string(),
                        center: String::new(),
                        right: "Auto-saved".to_string(),
                    },
                };
                let _ = doc.push_paragraph("title", "Weekly Product Sync");
                let _ = doc.push_paragraph("heading-1", "Action Items");
                let _ = doc.push_paragraph("action-item", "Finalize Apple Pages inspector controls.");
                let _ = doc.push_paragraph("action-item", "Verify multi-page header and footer flow.");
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
                right: "Page {page}".to_string(),
            },
            footer: ThreeColumnBand {
                left: "Computer Science".to_string(),
                center: String::new(),
                right: "Fall 2026".to_string(),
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
            "pub fn transition(state: SaveState, event: SaveEvent) -> SaveState {\n    match (state, event) {\n        (s, _) => s,\n    }\n}",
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
            kind: BlockKind::paragraph(text),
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

    pub fn insert_block_after(&mut self, index: usize, style: StyleId, kind: BlockKind) -> BlockId {
        let id = self.alloc_block_id();
        let insert_at = if self.blocks.is_empty() {
            0
        } else {
            (index + 1).min(self.blocks.len())
        };
        self.blocks.insert(insert_at, Block { id, style, kind });
        id
    }

    pub fn insert_table_after(
        &mut self,
        index: usize,
        rows: usize,
        cols: usize,
        header_row: bool,
    ) -> BlockId {
        self.insert_block_after(
            index,
            StyleId::new("body"),
            BlockKind::Table(TableBlock::new(rows, cols, header_row)),
        )
    }

    pub fn insert_image_after(&mut self, index: usize, image: ImageBlock) -> BlockId {
        self.insert_block_after(index, StyleId::new("body"), BlockKind::Image(image))
    }

    pub fn insert_divider_after(&mut self, index: usize) -> BlockId {
        self.insert_block_after(index, StyleId::new("body"), BlockKind::Divider)
    }

    pub fn insert_checklist_after(&mut self, index: usize, items: Vec<ChecklistItem>) -> BlockId {
        let items = if items.is_empty() { vec![ChecklistItem::new("", false)] } else { items };
        self.insert_block_after(index, StyleId::new("body"), BlockKind::Checklist(ChecklistBlock { items }))
    }

    pub fn insert_math_after(&mut self, index: usize, source: impl Into<String>, display: bool) -> BlockId {
        self.insert_block_after(
            index,
            StyleId::new("body"),
            BlockKind::Math(MathBlock { source: source.into(), display }),
        )
    }

    /// Inserts a generated table-of-contents block after `index`.
    pub fn insert_toc_after(&mut self, index: usize, toc: TocBlock) -> BlockId {
        self.insert_block_after(index, StyleId::new("body"), BlockKind::TableOfContents(toc))
    }

    /// Ticks or unticks one checklist item; returns its new done state.
    pub fn toggle_checklist_item(&mut self, block_id: BlockId, item_idx: usize) -> Result<bool, CoreError> {
        let block = self.block_mut(block_id)?;
        let BlockKind::Checklist(list) = &mut block.kind else {
            return Err(CoreError::InvalidDocument("Block is not a checklist"));
        };
        let Some(item) = list.items.get_mut(item_idx) else {
            return Err(CoreError::InvalidDocument("Checklist item out of range"));
        };
        item.done = !item.done;
        Ok(item.done)
    }

    /// Splits the checklist item holding `pos` at its offset (Enter): the tail becomes a new
    /// unticked item right after it. Enter on an empty item exits the checklist instead: the
    /// item is dropped and a paragraph follows the block. Returns the caret to place.
    pub fn split_checklist_at(&mut self, pos: DocPos) -> Result<DocPos, CoreError> {
        if self.blocks.is_empty() {
            return Err(CoreError::InvalidDocument("Split checklist in a document with no blocks"));
        }
        let index = pos.block_idx.min(self.blocks.len() - 1);
        let id = self.blocks[index].id;
        let BlockKind::Checklist(list) = &self.blocks[index].kind else {
            return Ok(pos);
        };
        if list.items.is_empty() {
            return Err(CoreError::InvalidDocument("Checklist has no items to split"));
        }
        let item_idx = ChecklistBlock::item_at_offset(&list.items, pos.offset);
        let item_start: usize = list.items[..item_idx].iter().map(|i| i.text.len() + 1).sum();
        let local = pos.offset.saturating_sub(item_start).min(list.items[item_idx].text.len());
        let local = list.items[item_idx].text.floor_char_boundary(local);
        if list.items[item_idx].text.is_empty() {
            // Empty item: leave the checklist (or turn the block into a paragraph when it was
            // the only item, so the document never holds an item-less checklist).
            if let BlockKind::Checklist(list) = &mut self.blocks[index].kind {
                list.items.remove(item_idx);
                if list.items.is_empty() {
                    self.blocks[index].kind = BlockKind::paragraph("");
                    return Ok(DocPos::at(index, 0));
                }
            }
            let new_id = self.insert_next_block_after(id)?;
            let new_idx = self.index_of(new_id)?;
            return Ok(DocPos::at(new_idx, 0));
        }
        if let BlockKind::Checklist(list) = &mut self.blocks[index].kind {
            let tail = list.items[item_idx].text[local..].to_string();
            list.items[item_idx].text.truncate(local);
            list.items.insert(item_idx + 1, ChecklistItem::new(tail, false));
        }
        Ok(DocPos::at(index, item_start + local + 1))
    }

    /// Inserts a new empty paragraph after `after_id` using that block style's `next_style` flow rule.
    pub fn insert_next_block_after(&mut self, after_id: BlockId) -> Result<BlockId, CoreError> {
        let index = self.index_of(after_id)?;
        let current_style = self.blocks[index].style.clone();
        let next_style = self.styles.next_style_for(&current_style)?;
        let id = self.alloc_block_id();
        self.blocks.insert(
            index + 1,
            Block {
                id,
                style: next_style,
                kind: BlockKind::paragraph(""),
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
        let block = self.block_mut(block_id)?;
        block.style = style_id;
        Ok(())
    }

    /// Re-points every block whose style is missing from `styles` at Body, restoring Body itself
    /// when the set lacks it, so no block can render or edit with an unknown style.
    pub fn normalize_styles(&mut self) {
        let body = StyleId::new("body");
        if self.styles.get(&body).is_none() {
            self.styles.upsert(StyleDef::body());
        }
        for block in &mut self.blocks {
            if self.styles.get(&block.style).is_none() {
                block.style = body.clone();
            }
        }
    }

    /// Replaces the whole style set (e.g. a saved vault Style Set), keeping every block valid.
    pub fn apply_style_set(&mut self, set: StyleSet) {
        self.styles = set;
        self.normalize_styles();
    }

    /// Deletes a custom style; its blocks fall back to Body.
    pub fn delete_style(&mut self, id: &StyleId) -> Result<StyleDef, CoreError> {
        let removed = self.styles.remove(id)?;
        self.normalize_styles();
        Ok(removed)
    }

    /// Effective [`ListKind`] for `block_idx` (per-paragraph override over style default).
    pub fn effective_list_kind(&self, block_idx: usize) -> ListKind {
        let Some(block) = self.blocks.get(block_idx) else {
            return ListKind::None;
        };
        let style_list = self
            .styles
            .get(&block.style)
            .map(|s| {
                if s.list_kind == ListKind::None && s.numbering.is_some() {
                    ListKind::CustomStyle
                } else {
                    s.list_kind
                }
            })
            .unwrap_or(ListKind::None);

        match &block.kind {
            BlockKind::Paragraph {
                list_override: Some(kind),
                ..
            } => *kind,
            BlockKind::Paragraph { .. } => style_list,
            _ => ListKind::None,
        }
    }

    /// Effective [`TextAlign`] for `block_idx`.
    pub fn effective_align(&self, block_idx: usize) -> TextAlign {
        let Some(block) = self.blocks.get(block_idx) else {
            return TextAlign::Left;
        };
        let style_align = self
            .styles
            .get(&block.style)
            .map(|s| s.align)
            .unwrap_or(TextAlign::Left);
        match &block.kind {
            BlockKind::Paragraph {
                align_override: Some(align),
                ..
            } => *align,
            BlockKind::Image(img) => img.align,
            _ => style_align,
        }
    }

    /// Effective left indent in points (`style.indent_pt + indent_level * 18.0 + list_hanging`).
    pub fn effective_indent_pt(&self, block_idx: usize) -> f32 {
        let Some(block) = self.blocks.get(block_idx) else {
            return 0.0;
        };
        let base = self
            .styles
            .get(&block.style)
            .map_or(0.0, |s| s.indent_pt);
        let extra = match &block.kind {
            BlockKind::Paragraph { indent_level, .. } => f32::from(*indent_level) * 18.0,
            _ => 0.0,
        };
        let list_pad = if self.effective_list_kind(block_idx).has_marker() {
            14.0
        } else {
            0.0
        };
        base + extra + list_pad
    }

    /// Replaces the plain text content of a paragraph or code block.
    pub fn set_block_text(
        &mut self,
        block_id: BlockId,
        text: impl Into<String>,
    ) -> Result<(), CoreError> {
        let block = self.block_mut(block_id)?;
        let text = text.into();
        match &mut block.kind {
            BlockKind::Paragraph { runs, .. } => {
                let format = runs.first().map(|r| r.format.clone()).unwrap_or_default();
                *runs = vec![InlineRun { text, format }];
            }
            BlockKind::Code(code) => {
                code.source = text;
            }
            BlockKind::Image(img) => {
                img.alt_text = text;
            }
            BlockKind::Checklist(list) => {
                list.items = ChecklistBlock::from_joined(&list.items, &text);
            }
            BlockKind::Math(math) => {
                math.source = text;
            }
            BlockKind::Table(_) | BlockKind::Divider | BlockKind::TableOfContents(_) => {}
        }
        Ok(())
    }

    /// Splits a paragraph block at `byte_offset` (clamped to UTF-8 char boundary).
    ///
    /// - Pressing Enter on an empty list item exits the list cleanly (returns `Ok(block_id)` in-place).
    /// - Splitting at the end of a non-empty paragraph follows `next_style` (and carries list continuation).
    /// - Splitting mid-paragraph preserves the current style and list settings on both halves.
    pub fn split_block_at(
        &mut self,
        block_id: BlockId,
        byte_offset: usize,
    ) -> Result<BlockId, CoreError> {
        let index = self.index_of(block_id)?;
        if matches!(self.blocks[index].kind, BlockKind::Checklist(_)) {
            // Follow the caret split_checklist_at placed: splitting an empty item exits
            // to a paragraph after the block, and callers derive the caret from our id.
            let caret = self.split_checklist_at(DocPos::at(index, byte_offset))?;
            return Ok(self.blocks.get(caret.block_idx).map_or(block_id, |b| b.id));
        }
        let current_style = self.blocks[index].style.clone();
        let active_list = self.effective_list_kind(index);

        // Pressing Enter on an empty bulleted/numbered item exits list mode cleanly!
        if self.blocks[index].plain_text().is_empty() && active_list.has_marker() {
            if let BlockKind::Paragraph {
                list_override,
                indent_level,
                ..
            } = &mut self.blocks[index].kind
            {
                if *indent_level > 0 {
                    *indent_level -= 1;
                } else {
                    *list_override = Some(ListKind::None);
                }
            }
            return Ok(block_id);
        }

        let (left_runs, right_runs, split_at_end, list_override, indent_level, align_override) =
            match &self.blocks[index].kind {
                BlockKind::Paragraph {
                    runs,
                    list_override,
                    indent_level,
                    align_override,
                    ..
                } => {
                    let total_len: usize = runs.iter().map(|r| r.text.len()).sum();
                    let clamped = byte_offset.min(total_len);
                    let (left, right) = split_runs_at(runs, clamped);
                    let trailing_empty = right.iter().all(|r| r.text.is_empty());
                    (
                        left,
                        right,
                        trailing_empty,
                        *list_override,
                        *indent_level,
                        *align_override,
                    )
                }
                _ => return self.insert_next_block_after(block_id),
            };

        let next_style = if split_at_end {
            self.styles.next_style_for(&current_style)?
        } else {
            current_style.clone()
        };

        // Keep explicit bullet/number list continuation across Enter unless the style itself transitioned.
        let inherited_list = if next_style == current_style {
            list_override
        } else {
            None
        };

        if let BlockKind::Paragraph { runs, .. } = &mut self.blocks[index].kind {
            *runs = left_runs;
        }

        let new_id = self.alloc_block_id();
        self.blocks.insert(
            index + 1,
            Block {
                id: new_id,
                style: next_style,
                kind: BlockKind::Paragraph {
                    runs: right_runs,
                    list_override: inherited_list,
                    indent_level,
                    align_override,
                    page_break_before: false,
                },
            },
        );
        Ok(new_id)
    }

    /// Backspace at column 0 of `block_id`: outdents or un-bullets a list paragraph first; otherwise
    /// joins it into the preceding block (see [`Self::join_with_previous`]).
    pub fn merge_with_previous(
        &mut self,
        block_id: BlockId,
    ) -> Result<Option<(BlockId, usize)>, CoreError> {
        let index = self.index_of(block_id)?;
        let effective = self.effective_list_kind(index);
        if let BlockKind::Paragraph {
            list_override,
            indent_level,
            ..
        } = &mut self.blocks[index].kind
        {
            if *indent_level > 0 {
                *indent_level -= 1;
                return Ok(Some((block_id, 0)));
            }
            // Un-bullet on the effective list, not just an override: a style-derived list (the
            // Body style redefined as bullets) un-bullets first too, via an explicit `None`
            // override, instead of merging straight into the previous paragraph. Numbering styles
            // (`CustomStyle`, e.g. Q2) merge as before: they are a flow, not a removable marker.
            let is_list = matches!(
                effective,
                ListKind::Bullet | ListKind::Dash | ListKind::Decimal | ListKind::LowerAlpha
            );
            if *list_override != Some(ListKind::None) && is_list {
                *list_override = Some(ListKind::None);
                return Ok(Some((block_id, 0)));
            }
        }
        Ok(self.join_with_previous(index))
    }

    /// Appends block `index` to the block before it and returns `(joined_block, join_offset)`.
    /// A preceding Divider is removed instead. Returns `None` when the pair cannot be joined
    /// (first block, or a table/image on either side).
    pub(crate) fn join_with_previous(&mut self, index: usize) -> Option<(BlockId, usize)> {
        if index == 0 || index >= self.blocks.len() {
            return None;
        }
        if matches!(self.blocks[index - 1].kind, BlockKind::Divider) {
            self.blocks.remove(index - 1);
            return Some((self.blocks[index - 1].id, 0));
        }

        // Two checklists merge item-wise; a checklist tail joining anything else keeps the
        // old rule below (its joined text as plain runs), and vice versa.
        if let BlockKind::Checklist(prev) = &self.blocks[index - 1].kind
            && let BlockKind::Checklist(cur) = &self.blocks[index].kind
        {
            let offset: usize = prev.items.iter().map(|i| i.text.len() + 1).sum();
            let extra = cur.items.clone();
            if let BlockKind::Checklist(prev) = &mut self.blocks[index - 1].kind {
                prev.items.extend(extra);
            }
            self.blocks.remove(index);
            return Some((self.blocks[index - 1].id, offset));
        }

        // Two code blocks join seamlessly (appending sources) instead of staying split
        // mid-selection; a code block joining a paragraph keeps the old rule below.
        if let BlockKind::Code(prev) = &self.blocks[index - 1].kind
            && let BlockKind::Code(cur) = &self.blocks[index].kind
        {
            let offset = prev.source.len();
            let source = cur.source.clone();
            if let BlockKind::Code(prev) = &mut self.blocks[index - 1].kind {
                prev.source.push_str(&source);
            }
            self.blocks.remove(index);
            return Some((self.blocks[index - 1].id, offset));
        }

        let current_runs = match &self.blocks[index].kind {
            BlockKind::Paragraph { runs, .. } => runs.clone(),
            BlockKind::Code(code) if code.source.is_empty() => Vec::new(),
            BlockKind::Divider => Vec::new(),
            BlockKind::Checklist(list) => vec![InlineRun::plain(ChecklistBlock::joined_text(&list.items))],
            BlockKind::Math(math) => vec![InlineRun::plain(math.source.clone())],
            _ => return None,
        };

        let prev_id = self.blocks[index - 1].id;
        let join_offset = match &mut self.blocks[index - 1].kind {
            BlockKind::Paragraph { runs, .. } => {
                let offset = runs.iter().map(|r| r.text.len()).sum();
                runs.extend(current_runs);
                *runs = normalize_runs(std::mem::take(runs));
                offset
            }
            BlockKind::Code(code) => {
                let offset = code.source.len();
                code.source.extend(current_runs.iter().map(|r| r.text.as_str()));
                offset
            }
            BlockKind::Checklist(list) => {
                let joined = ChecklistBlock::joined_text(&list.items);
                let offset = joined.len();
                let tail = current_runs.iter().map(|r| r.text.as_str()).collect::<String>();
                // A joined tail that itself contains newlines becomes extra items, so a
                // paragraph merged into a checklist keeps its line breaks as items.
                let mut items = ChecklistBlock::from_joined(&list.items, &format!("{joined}{tail}"));
                if items.is_empty() {
                    items.push(ChecklistItem::new(String::new(), false));
                }
                list.items = items;
                offset
            }
            BlockKind::Math(math) => {
                let offset = math.source.len();
                math.source.extend(current_runs.iter().map(|r| r.text.as_str()));
                offset
            }
            _ => return None,
        };

        self.blocks.remove(index);
        Some((prev_id, join_offset))
    }

    /// Toggles `flag` across `range` (UTF-8 byte offsets) inside one paragraph block.
    /// An empty `range` is a no-op: a collapsed caret formats newly typed text via a pending
    /// format instead, never the whole paragraph.
    pub fn toggle_inline_format(
        &mut self,
        block_id: BlockId,
        range: Range<usize>,
        flag: FormatFlag,
    ) -> Result<(), CoreError> {
        let index = self.index_of(block_id)?;
        self.toggle_format_doc_range(
            DocPos::at(index, range.start),
            DocPos::at(index, range.end),
            flag,
        );
        Ok(())
    }

    /// Mutates character-level [`TextFormat`] attributes across a non-empty `range` inside one block.
    pub fn mutate_inline_format(
        &mut self,
        block_id: BlockId,
        range: Range<usize>,
        mutate: impl Fn(&mut TextFormat),
    ) -> Result<(), CoreError> {
        let block = self.block_mut(block_id)?;
        let BlockKind::Paragraph { runs, .. } = &mut block.kind else {
            return Ok(());
        };
        let total_len: usize = runs.iter().map(|r| r.text.len()).sum();
        // Same whole-char rule as `replace_range_with_format`: floor the start, ceil the end.
        let start = floor_run_boundary(runs, range.start.min(total_len));
        let end = ceil_run_boundary(runs, range.end.min(total_len)).max(start);
        if start >= end {
            return Ok(());
        }
        let (before, rest) = split_runs_at(runs, start);
        let (mut middle, after) = split_runs_at(&rest, end - start);
        for run in &mut middle {
            mutate(&mut run.format);
        }
        let mut combined = before;
        combined.extend(middle);
        combined.extend(after);
        *runs = normalize_runs(combined);
        Ok(())
    }

    /// Per-block `(block_idx, byte_range)` slices covered by the continuous `[a..b]` range.
    fn block_ranges(&self, a: DocPos, b: DocPos) -> Vec<(usize, Range<usize>)> {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if self.blocks.is_empty() || start == end {
            return Vec::new();
        }
        let max_idx = self.blocks.len() - 1;
        let (s_idx, e_idx) = (start.block_idx.min(max_idx), end.block_idx.min(max_idx));
        (s_idx..=e_idx)
            .map(|idx| {
                let len = self.blocks[idx].plain_text().len();
                let s = if idx == s_idx { start.offset.min(len) } else { 0 };
                let e = if idx == e_idx { end.offset.min(len) } else { len };
                (idx, s..e.max(s))
            })
            .collect()
    }

    /// Mutates character-level [`TextFormat`] attributes across a continuous `[a..b]` document range.
    pub fn mutate_format_doc_range(
        &mut self,
        a: DocPos,
        b: DocPos,
        mutate: impl Fn(&mut TextFormat),
    ) {
        for (idx, range) in self.block_ranges(a, b) {
            let id = self.blocks[idx].id;
            let _ = self.mutate_inline_format(id, range, &mutate);
        }
    }

    /// Whether every non-empty run inside `[a..b]` already has `flag` (vacuously true when no
    /// paragraph text is covered).
    pub fn range_has_flag(&self, a: DocPos, b: DocPos, flag: FormatFlag) -> bool {
        self.block_ranges(a, b).into_iter().all(|(idx, range)| match &self.blocks[idx].kind {
            BlockKind::Paragraph { runs, .. } => {
                // Floor start / ceil end, exactly as mutate_inline_format applies the
                // toggle: the decision must read every character the mutation touches.
                let total: usize = runs.iter().map(|r| r.text.len()).sum();
                let start = floor_run_boundary(runs, range.start.min(total));
                let end = ceil_run_boundary(runs, range.end.min(total)).max(start);
                let (_, rest) = split_runs_at(runs, start);
                let (middle, _) = split_runs_at(&rest, end - start);
                middle
                    .iter()
                    .filter(|r| !r.text.is_empty())
                    .all(|r| r.format.has(flag))
            }
            _ => true,
        })
    }

    /// Replaces `range` inside a paragraph or code block with `replacement`, inheriting the inline
    /// formatting at `range.start`.
    pub fn replace_range(
        &mut self,
        block_id: BlockId,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<usize, CoreError> {
        self.replace_range_with_format(block_id, range, replacement, None)
    }

    /// Replaces `range` inside a paragraph or code block, using `explicit_format` when supplied
    /// (for typing with active `pending_format` at a collapsed caret).
    pub fn replace_range_with_format(
        &mut self,
        block_id: BlockId,
        range: Range<usize>,
        replacement: &str,
        explicit_format: Option<TextFormat>,
    ) -> Result<usize, CoreError> {
        let block = self.block_mut(block_id)?;

        match &mut block.kind {
            BlockKind::Paragraph { runs, .. } => {
                let total: usize = runs.iter().map(|r| r.text.len()).sum();
                // Start floors and end ceils to char boundaries in run coordinates, as the
                // Code/Image/Table arms below do in theirs: a mid-character range removes the
                // whole characters it touches instead of a raw byte slice that silently removes
                // nothing. A pure insert point (empty range) keeps both ends floored, so inserting
                // mid-character lands before that character rather than replacing it.
                let start = floor_run_boundary(runs, range.start.min(total));
                let end = if range.end > range.start {
                    ceil_run_boundary(runs, range.end.min(total))
                } else {
                    floor_run_boundary(runs, range.end.min(total))
                }
                .max(start);

                let (before, rest) = split_runs_at(runs, start);
                let (_removed, after) = split_runs_at(&rest, end - start);

                let active_fmt = explicit_format.unwrap_or_else(|| {
                    before
                        .iter()
                        .rev()
                        .find(|r| !r.text.is_empty())
                        .or_else(|| after.iter().find(|r| !r.text.is_empty()))
                        .map(|r| r.format.clone())
                        .unwrap_or_default()
                });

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
                let (start, end) = text_range_bounds(&code.source, range);
                code.source.replace_range(start..end, replacement);
                Ok(start + replacement.len())
            }
            BlockKind::Image(img) => {
                let (start, end) = text_range_bounds(&img.alt_text, range);
                img.alt_text.replace_range(start..end, replacement);
                Ok(start + replacement.len())
            }
            BlockKind::Checklist(list) => {
                // Checklist text is its items joined by newlines: edit across the joined
                // text, then rebuild items segment-wise so done flags stay with their item
                // (see checklist_after_replace) instead of shuffling by position.
                let joined = ChecklistBlock::joined_text(&list.items);
                let (start, end) = text_range_bounds(&joined, range);
                list.items = checklist_after_replace(&list.items, start, end, replacement);
                Ok(start + replacement.len())
            }
            BlockKind::Math(math) => {
                let (start, end) = text_range_bounds(&math.source, range);
                math.source.replace_range(start..end, replacement);
                Ok(start + replacement.len())
            }
            BlockKind::Table(_) | BlockKind::Divider | BlockKind::TableOfContents(_) => Ok(0),
        }
    }

    /// Replaces `range` inside a specific cell of a `TableBlock`.
    pub fn replace_table_cell_range(
        &mut self,
        block_id: BlockId,
        cell_idx: usize,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<usize, CoreError> {
        let block = self.block_mut(block_id)?;
        let BlockKind::Table(table) = &mut block.kind else {
            return Ok(0);
        };
        // cell_text_mut clamps through coords(), so without this guard a phantom index
        // would silently edit the last cell instead of the cell the caller named.
        if cell_idx >= table.cell_count() {
            return Ok(0);
        }
        let Some(cell) = table.cell_text_mut(cell_idx) else {
            return Ok(0);
        };
        let (start, end) = text_range_bounds(cell, range);
        cell.replace_range(start..end, replacement);
        Ok(start + replacement.len())
    }

    /// Returns the active [`TextFormat`] at `offset` inside a paragraph block.
    pub fn format_at(&self, block_id: BlockId, offset: usize) -> TextFormat {
        let Some(block) = self.blocks.iter().find(|b| b.id == block_id) else {
            return TextFormat::default();
        };
        let BlockKind::Paragraph { runs, .. } = &block.kind else {
            return TextFormat::default();
        };
        let mut cursor = 0usize;
        for run in runs {
            let end = cursor + run.text.len();
            if offset == 0 && !run.text.is_empty() {
                return run.format.clone();
            }
            if offset > cursor && offset <= end {
                return run.format.clone();
            }
            cursor = end;
        }
        runs.last().map(|r| r.format.clone()).unwrap_or_default()
    }

    /// The hyperlink target under `pos`, if the caret sits in a linked run.
    pub fn link_at(&self, pos: DocPos) -> Option<String> {
        let block = self.blocks.get(pos.block_idx)?;
        if !matches!(block.kind, BlockKind::Paragraph { .. }) {
            return None;
        }
        self.format_at(block.id, pos.offset).link
    }

    /// Turns URL-looking spans inside `range` of a paragraph into links (the paste
    /// autoformat Pages/Docs apply): each detected span keeps its run formatting and gains
    /// the target. Spans already linked are left alone.
    pub fn linkify_block_range(&mut self, block_id: BlockId, range: std::ops::Range<usize>) {
        let Some(idx) = self.blocks.iter().position(|b| b.id == block_id) else {
            return;
        };
        let BlockKind::Paragraph { runs, .. } = &self.blocks[idx].kind else {
            return;
        };
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let urls = find_urls(&text)
            .into_iter()
            .filter(|url| range.start <= url.start && url.end <= range.end.max(range.start))
            .collect::<Vec<_>>();
        if urls.is_empty() {
            return;
        }
        // Split at every span edge, then tag the runs that are exactly a span.
        let mut edges: Vec<usize> = Vec::new();
        for url in &urls {
            edges.push(url.start);
            edges.push(url.end);
        }
        // Slice at every edge without normalizing between cuts (split_runs_at would merge
        // same-format neighbours back across the first edge).
        let mut split: Vec<InlineRun> = Vec::new();
        let mut cursor = 0usize;
        for run in runs.iter() {
            let run_end = cursor + run.text.len();
            let mut cuts: Vec<usize> = edges
                .iter()
                .filter(|&&e| e > cursor && e < run_end)
                .map(|&e| e - cursor)
                .collect();
            cuts.sort_unstable();
            let mut prev = 0usize;
            for cut in cuts.into_iter().chain(std::iter::once(run.text.len())) {
                if cut > prev {
                    split.push(InlineRun {
                        text: run.text[prev..cut].to_string(),
                        format: run.format.clone(),
                    });
                }
                prev = cut;
            }
            cursor = run_end;
        }
        let mut cursor = 0usize;
        for run in &mut split {
            let start = cursor;
            let end = cursor + run.text.len();
            cursor = end;
            if run.format.link.is_none()
                && let Some(url) = urls.iter().find(|u| u.start == start && u.end == end)
            {
                run.format.link = Some(url.href.clone());
            }
        }
        if let BlockKind::Paragraph { runs: slot, .. } = &mut self.blocks[idx].kind {
            *slot = normalize_runs(split);
        }
    }

    /// Sets or clears (`None`) the hyperlink target across a document range.
    pub fn set_link_doc_range(&mut self, a: DocPos, b: DocPos, link: Option<String>) {
        let target = link.clone();
        self.mutate_format_doc_range(a, b, |fmt| fmt.link = target.clone());
    }

    /// Returns `(word_count, char_count)` across all text, code, and table blocks in the document.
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

    /// Extracts plain text across a continuous `[a..b]` document range.
    pub fn extract_doc_range(&self, a: DocPos, b: DocPos) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if self.blocks.is_empty() || start == end {
            return String::new();
        }
        let max_idx = self.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);

        if s_idx == e_idx && start.cell_idx == end.cell_idx {
            let text = self.blocks[s_idx].cell_text(start.cell_idx);
            let s = text.floor_char_boundary(start.offset.min(text.len()));
            let e = text.floor_char_boundary(end.offset.min(text.len()).max(s));
            return text[s..e].to_string();
        }

        // Slice per text unit (a table contributes one segment per covered cell, from the start
        // cell's offset / to the end cell's offset): slicing a table's joined plain text by cell
        // offsets would return empty or shifted text for any multi-cell selection.
        let mut units: Vec<String> = Vec::new();
        for (off, block) in self.blocks[s_idx..=e_idx].iter().enumerate() {
            let idx = s_idx + off;
            match &block.kind {
                BlockKind::Table(table) => {
                    let count = table.cell_count().max(1);
                    let from = if idx == s_idx { start.cell_idx.min(count - 1) } else { 0 };
                    let to = if idx == e_idx { end.cell_idx.min(count - 1) } else { count - 1 };
                    for c in from..=to {
                        let text = self.blocks[idx].cell_text(c);
                        let (a, b) = if idx == s_idx && c == from {
                            (text.floor_char_boundary(start.offset.min(text.len())), text.len())
                        } else if idx == e_idx && c == to {
                            (0, text.floor_char_boundary(end.offset.min(text.len())))
                        } else {
                            (0, text.len())
                        };
                        units.push(text[a..b].to_string());
                    }
                }
                _ => {
                    let text = block.plain_text();
                    let a = if idx == s_idx { text.floor_char_boundary(start.offset.min(text.len())) } else { 0 };
                    let b = if idx == e_idx {
                        text.floor_char_boundary(end.offset.min(text.len()).max(a))
                    } else {
                        text.len()
                    };
                    units.push(text[a..b].to_string());
                }
            }
        }
        units.join("\n")
    }

    /// Deletes a continuous `[a..b]` range that may span multiple blocks, merging start and end
    /// paragraphs seamlessly. Returns the resulting collapsed caret position.
    /// The typed blocks covered by `[a..b]`, sliced at both edges: the rich-clipboard payload.
    /// Paragraph runs keep their formatting, tables keep their shape (cells outside the linear
    /// range blanked), and partial code/checklist/math text slices like `extract_doc_range`.
    /// Block ids are the source ids; `insert_blocks_at` reassigns them on the way in.
    pub fn extract_doc_blocks(&self, a: DocPos, b: DocPos) -> Vec<Block> {
        if self.blocks.is_empty() || a == b {
            return Vec::new();
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let max_idx = self.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);
        // Whole-character slice bounds for one text unit: floor the start, ceil the end.
        let bounds = |text: &str, lo: usize, hi: usize| -> (usize, usize) {
            let lo = text.floor_char_boundary(lo.min(text.len()));
            let hi = if hi > lo {
                text.ceil_char_boundary(hi.min(text.len()))
            } else {
                lo
            };
            (lo, hi.max(lo))
        };
        let mut out: Vec<Block> = Vec::new();
        for (idx, block) in self.blocks.iter().enumerate().take(e_idx + 1).skip(s_idx) {
            let first = idx == s_idx;
            let last = idx == e_idx;
            match &block.kind {
                BlockKind::Table(table) => {
                    let count = table.cell_count().max(1);
                    let cols = table.cols.max(1);
                    let cell_lo = if first { start.cell_idx.min(count - 1) } else { 0 };
                    let cell_hi = if last { end.cell_idx.min(count - 1) } else { count - 1 };
                    if cell_lo > cell_hi {
                        continue;
                    }
                    let r0 = cell_lo / cols;
                    let r1 = cell_hi / cols;
                    let mut sliced = TableBlock::new(r1 - r0 + 1, cols, r0 == 0 && table.header_row);
                    for r in r0..=r1 {
                        for c in 0..cols {
                            let cell = r * cols + c;
                            let mut text = String::new();
                            if (cell_lo..=cell_hi).contains(&cell) {
                                let raw = table.cell_text(cell);
                                let lo = if cell == cell_lo && first { start.offset } else { 0 };
                                let hi = if cell == cell_hi && last { end.offset } else { raw.len() };
                                let (lo, hi) = bounds(raw, lo, hi);
                                text = raw[lo..hi].to_string();
                            }
                            if let Some(slot) = sliced.cell_text_mut((r - r0) * cols + c) {
                                *slot = text;
                            }
                        }
                    }
                    out.push(Block { id: block.id, style: block.style.clone(), kind: BlockKind::Table(sliced) });
                }
                BlockKind::Paragraph { runs, list_override, indent_level, align_override, page_break_before } => {
                    let text_len: usize = runs.iter().map(|r| r.text.len()).sum();
                    let lo = if first { start.offset } else { 0 };
                    let hi = if last { end.offset } else { text_len };
                    let lo = lo.min(text_len);
                    let hi = hi.min(text_len).max(lo);
                    // Same whole-char bounds as the other arms' bounds(): floor lo, ceil hi.
                    let lo = floor_run_boundary(runs, lo);
                    let hi = if hi > lo {
                        ceil_run_boundary(runs, hi).max(lo)
                    } else {
                        lo
                    };
                    let (_, rest) = split_runs_at(runs, lo);
                    let (mid, _) = split_runs_at(&rest, hi - lo);
                    out.push(Block {
                        id: block.id,
                        style: block.style.clone(),
                        kind: BlockKind::Paragraph {
                            runs: mid,
                            list_override: *list_override,
                            indent_level: *indent_level,
                            align_override: *align_override,
                            page_break_before: *page_break_before,
                        },
                    });
                }
                BlockKind::Code(code) => {
                    let lo = if first { start.offset } else { 0 };
                    let hi = if last { end.offset } else { code.source.len() };
                    let (lo, hi) = bounds(&code.source, lo, hi);
                    out.push(Block {
                        id: block.id,
                        style: block.style.clone(),
                        kind: BlockKind::Code(CodeBlock {
                            language: code.language.clone(),
                            source: code.source[lo..hi].to_string(),
                            show_line_numbers: code.show_line_numbers,
                        }),
                    });
                }
                BlockKind::Checklist(list) => {
                    let joined = ChecklistBlock::joined_text(&list.items);
                    let lo = if first { start.offset } else { 0 };
                    let hi = if last { end.offset } else { joined.len() };
                    let (lo, hi) = bounds(&joined, lo, hi);
                    let items = ChecklistBlock::from_joined(&list.items, &joined[lo..hi]);
                    out.push(Block {
                        id: block.id,
                        style: block.style.clone(),
                        kind: BlockKind::Checklist(ChecklistBlock { items }),
                    });
                }
                BlockKind::Math(math) => {
                    let lo = if first { start.offset } else { 0 };
                    let hi = if last { end.offset } else { math.source.len() };
                    let (lo, hi) = bounds(&math.source, lo, hi);
                    out.push(Block {
                        id: block.id,
                        style: block.style.clone(),
                        kind: BlockKind::Math(MathBlock { source: math.source[lo..hi].to_string(), display: math.display }),
                    });
                }
                BlockKind::Image(_) | BlockKind::Divider | BlockKind::TableOfContents(_) => {
                    // No editable unit of their own: included when the selection fully covers
                    // them (strictly inside, or the whole selection is this block).
                    if (s_idx < idx && idx < e_idx) || (first && last) {
                        out.push(block.clone());
                    }
                }
            }
        }
        out
    }

    /// Inserts typed blocks at `pos` with word-processor paste semantics: a table pasted onto
    /// a table cell fills cells from the caret (growing the table), a paragraph pasted into a
    /// paragraph merges its runs at the caret, and multi-block pastes split the current
    /// paragraph so the first/last pasted paragraphs join the surrounding text. Returns the
    /// caret just after the pasted content.
    pub fn insert_blocks_at(&mut self, pos: DocPos, blocks: Vec<Block>) -> DocPos {
        if blocks.is_empty() || self.blocks.is_empty() {
            return pos;
        }
        let target_idx = pos.block_idx.min(self.blocks.len() - 1);
        let target_id = self.blocks[target_idx].id;

        if matches!(self.blocks[target_idx].kind, BlockKind::Table(_)) {
            if blocks.len() == 1
                && let BlockKind::Table(src) = &blocks[0].kind
            {
                return self.fill_table_cells(pos, src);
            }
            // Anything else pasted into a cell lands as cell text.
            let count = self.blocks[target_idx].cell_text_count().max(1);
            let cell = pos.cell_idx.min(count - 1);
            let text = blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>().join("\n");
            let caret = self
                .replace_table_cell_range(target_id, cell, pos.offset..pos.offset, &text)
                .unwrap_or(pos.offset);
            return DocPos::cell(target_idx, cell, caret);
        }

        if blocks.len() == 1 {
            let block = &blocks[0];
            let in_paragraph = matches!(self.blocks[target_idx].kind, BlockKind::Paragraph { .. });
            match &block.kind {
                BlockKind::Paragraph { runs, .. } if in_paragraph => {
                    return self.insert_runs_at(pos, runs);
                }
                // A paragraph pasted into a textual block (code, caption, checklist, math)
                // merges its text at the caret, like plain-text paste — Divider and TOC
                // targets start the following paragraph inside insert_plain_text.
                BlockKind::Paragraph { .. } => {
                    return self.insert_plain_text(pos, &block.plain_text());
                }
                BlockKind::Code(code) if matches!(self.blocks[target_idx].kind, BlockKind::Code(_)) => {
                    let text = code.source.clone();
                    return self.insert_plain_text(pos, &text);
                }
                _ => {}
            }
            // A whole block pasted mid-paragraph lands between the halves split at the
            // caret (the multi-block path's semantics); at the very end it simply follows.
            if in_paragraph && pos.offset < self.blocks[target_idx].plain_text().len() {
                let _ = self.split_block_at(target_id, pos.offset);
            }
            let id = match &block.kind {
                BlockKind::Checklist(list) => self.insert_checklist_after(target_idx, list.items.clone()),
                BlockKind::Math(math) => {
                    self.insert_math_after(target_idx, math.source.clone(), math.display)
                }
                _ => self.insert_block_after(target_idx, block.style.clone(), block.kind.clone()),
            };
            let idx = self.index_of(id).unwrap_or(target_idx);
            return self.end_pos(idx);
        }

        // Multi-block paste. A paragraph target splits at the caret: the first pasted
        // paragraph joins the left half and the last joins the right half (the standard
        // word-processor merge), everything between lands as whole blocks in between.
        let mut blocks: Vec<Block> = blocks;
        let split_para = matches!(self.blocks[target_idx].kind, BlockKind::Paragraph { .. });
        let (right_idx, mut insert_after_idx) = if split_para {
            let right_id = self.split_block_at(target_id, pos.offset).unwrap_or(target_id);
            let right_idx = self.index_of(right_id).unwrap_or(target_idx);
            (Some(right_idx.min(self.blocks.len() - 1)), target_idx)
        } else {
            (None, target_idx)
        };
        let right_idx = right_idx.unwrap_or(target_idx);

        if split_para
            && matches!(blocks.first().map(|b| &b.kind), Some(BlockKind::Paragraph { .. }))
        {
            let first = blocks.remove(0);
            if let BlockKind::Paragraph { runs, .. } = first.kind {
                self.append_runs_to_block(target_idx, runs);
            }
        }
        let mut last_merged_len: Option<usize> = None;
        if split_para
            && !blocks.is_empty()
            && matches!(blocks.last().map(|b| &b.kind), Some(BlockKind::Paragraph { .. }))
            && let Some(last) = blocks.pop() {
                if let BlockKind::Paragraph { runs, .. } = &last.kind {
                    last_merged_len = Some(runs.iter().map(|r| r.text.len()).sum());
                }
                if let BlockKind::Paragraph { runs, .. } = last.kind {
                    self.prepend_runs_to_block(right_idx, runs);
                }
            }
        for block in blocks {
            let id = self.insert_block_after(insert_after_idx, block.style, block.kind);
            insert_after_idx = self.index_of(id).unwrap_or(insert_after_idx + 1);
        }
        match last_merged_len {
            // The paste caret sits where pasted text ends and the split remainder begins:
            // the right half now lives after however many whole blocks were inserted.
            Some(len) => DocPos::at(right_idx + (insert_after_idx - target_idx), len),
            None => self.end_pos(insert_after_idx),
        }
    }

    /// Inserts runs (with formatting) at `pos` inside a paragraph block.
    fn insert_runs_at(&mut self, pos: DocPos, runs: &[InlineRun]) -> DocPos {
        if self.blocks.get(pos.block_idx).is_none() {
            return pos;
        }
        let total: usize = self.blocks[pos.block_idx].plain_text().len();
        let insert_at = pos.offset.min(total);
        if let Some(block) = self.blocks.get_mut(pos.block_idx)
            && let BlockKind::Paragraph { runs: slot, .. } = &mut block.kind
        {
            let (before, after) = split_runs_at(slot, insert_at);
            let mut combined = before;
            combined.extend(runs.iter().cloned());
            combined.extend(after);
            *slot = normalize_runs(combined);
        }
        let added: usize = runs.iter().map(|r| r.text.len()).sum();
        DocPos::at(pos.block_idx, insert_at + added)
    }

    fn append_runs_to_block(&mut self, block_idx: usize, runs: Vec<InlineRun>) {
        if let Some(block) = self.blocks.get_mut(block_idx)
            && let BlockKind::Paragraph { runs: slot, .. } = &mut block.kind
        {
            slot.extend(runs);
            *slot = normalize_runs(std::mem::take(slot));
        }
    }

    fn prepend_runs_to_block(&mut self, block_idx: usize, runs: Vec<InlineRun>) {
        if let Some(block) = self.blocks.get_mut(block_idx)
            && let BlockKind::Paragraph { runs: slot, .. } = &mut block.kind
        {
            let mut combined = runs;
            combined.extend(std::mem::take(slot));
            *slot = normalize_runs(combined);
        }
    }

    /// Fills table cells from `pos`'s cell with `src`'s grid, growing the target table as
    /// needed (the spreadsheet paste). Returns the caret at the end of the last filled cell.
    pub(crate) fn fill_table_cells(&mut self, pos: DocPos, src: &TableBlock) -> DocPos {
        let target_idx = pos.block_idx.min(self.blocks.len() - 1);
        let target_id = self.blocks[target_idx].id;
        let BlockKind::Table(target) = &self.blocks[target_idx].kind else {
            return pos;
        };
        let cols = target.cols.max(1);
        let cell_idx = pos.cell_idx.min(target.cell_count().max(1) - 1);
        let (r0, c0) = (cell_idx / cols, cell_idx % cols);
        let needed_rows = r0 + src.rows;
        let needed_cols = c0 + src.cols;
        let BlockKind::Table(target) = &mut self.blocks[target_idx].kind else {
            return pos;
        };
        while target.rows < needed_rows {
            target.add_row();
        }
        while target.cols < needed_cols {
            target.add_col();
        }
        let _ = target_id;
        let mut last_cell = cell_idx;
        for sr in 0..src.rows {
            for sc in 0..src.cols {
                let cell = (r0 + sr) * needed_cols.max(1) + (c0 + sc);
                let text = src.cell_text(sr * src.cols.max(1) + sc).to_string();
                let id = self.blocks[target_idx].id;
                let _ = self.replace_table_cell_range(id, cell, 0..usize::MAX, &text);
                last_cell = cell;
            }
        }
        let len = self.blocks[target_idx].cell_text(last_cell).len();
        DocPos::cell(target_idx, last_cell, len)
    }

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
            if matches!(self.blocks[s_idx].kind, BlockKind::Table(_)) {
                // Clamp cells exactly as the multi-block path below: `cell_text` clamps an
                // out-of-range cell to the last one, so an unclamped loop would treat phantom
                // cells as middle cells and wipe the last cell past the selection (and spin
                // ~forever on a huge index).
                let count = self.blocks[s_idx].cell_text_count().max(1);
                let from = start.cell_idx.min(count - 1);
                let to = end.cell_idx.min(count - 1);
                if from == to {
                    let caret = self
                        .replace_table_cell_range(id, from, start.offset..end.offset, "")
                        .unwrap_or(start.offset);
                    return DocPos::cell(s_idx, from, caret);
                }
                let mut caret = start.offset;
                for c in from..=to {
                    let len = self.blocks[s_idx].cell_text(c).len();
                    let r = if c == from {
                        start.offset.min(len)..len
                    } else if c == to {
                        0..end.offset.min(len)
                    } else {
                        0..len
                    };
                    let replaced = self.replace_table_cell_range(id, c, r, "").unwrap_or(start.offset);
                    if c == from {
                        caret = replaced;
                    }
                }
                return DocPos::cell(s_idx, from, caret);
            }
            let caret = self
                .replace_range(id, start.offset..end.offset, "")
                .unwrap_or(start.offset);
            return DocPos::at(s_idx, caret);
        }

        // Truncate the ends per text unit, exactly as the single-block path does: a table end
        // clears from `offset` through its last covered cell (never a `replace_range` no-op on the
        // table's joined text, which left the selected cell text behind).
        let s_id = self.blocks[s_idx].id;
        let s_len = self.blocks[s_idx].plain_text().len();
        let s_off = start.offset.min(s_len);
        let start_is_table = matches!(self.blocks[s_idx].kind, BlockKind::Table(_));
        let end_is_table = matches!(self.blocks[e_idx].kind, BlockKind::Table(_));
        let mut caret = DocPos::at(s_idx, s_off);
        if start_is_table {
            let count = self.blocks[s_idx].cell_text_count();
            let from = start.cell_idx.min(count - 1);
            for c in from..count {
                let len = self.blocks[s_idx].cell_text(c).len();
                let r = if c == from { start.offset.min(len)..len } else { 0..len };
                let replaced = self.replace_table_cell_range(s_id, c, r, "").unwrap_or(start.offset);
                if c == from {
                    caret = DocPos::cell(s_idx, from, replaced);
                }
            }
        } else {
            let _ = self.replace_range(s_id, s_off..s_len, "");
        }

        let e_id = self.blocks[e_idx].id;
        if end_is_table {
            let count = self.blocks[e_idx].cell_text_count();
            let to = end.cell_idx.min(count - 1);
            for c in 0..=to {
                let len = self.blocks[e_idx].cell_text(c).len();
                let r = if c == to { 0..end.offset.min(len) } else { 0..len };
                let _ = self.replace_table_cell_range(e_id, c, r, "");
            }
        } else {
            let e_off = end.offset.min(self.blocks[e_idx].plain_text().len());
            let _ = self.replace_range(e_id, 0..e_off, "");
        }

        if e_idx > s_idx + 1 {
            self.blocks.drain((s_idx + 1)..e_idx);
        }
        if start_is_table || end_is_table {
            // A table never joins into its neighbour; the truncated ends stay separate blocks.
            return caret;
        }
        match self.join_with_previous(s_idx + 1) {
            Some((_, join_off)) => DocPos::at(s_idx, join_off),
            None => DocPos::at(s_idx, s_off),
        }
    }

    /// Toggles `flag` across a continuous `[a..b]` document range as one decision: when every
    /// covered run already has `flag` it is cleared everywhere, otherwise it is set everywhere.
    pub fn toggle_format_doc_range(&mut self, a: DocPos, b: DocPos, flag: FormatFlag) {
        let target = !self.range_has_flag(a, b, flag);
        self.mutate_format_doc_range(a, b, |fmt| fmt.set(flag, target));
    }

    /// The entries a table-of-contents block lists: every paragraph whose style has an
    /// outline level within `toc.max_level`, in document order, with its auto-numbering
    /// prefix folded into the text. Page numbers come from the caller's pagination
    /// (`page_of` maps a block index to its 0-based page, when the renderer has pages).
    pub fn toc_entries(&self, toc: &TocBlock, page_of: &dyn Fn(usize) -> Option<usize>) -> Vec<TocEntry> {
        let prefixes = self.resolved_prefixes();
        let mut out = Vec::new();
        for (idx, block) in self.blocks.iter().enumerate() {
            if !matches!(block.kind, BlockKind::Paragraph { .. }) {
                continue;
            }
            let Some(level) = self.styles.outline_level_of(&block.style) else {
                continue;
            };
            if level > toc.max_level.max(1) {
                continue;
            }
            let text = format!("{}{}", prefixes[idx].clone().unwrap_or_default(), block.plain_text());
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            out.push(TocEntry {
                block_idx: idx,
                block_id: block.id,
                level,
                text: text.to_string(),
                page: page_of(idx),
            });
        }
        out
    }

    /// Computes formatted markers/prefixes (`"•  "`, `"1.  "`, `"Q1. "`) for every block in order,
    /// handling both style [`AutoNumbering`] rules and ad-hoc paragraph lists.
    pub fn resolved_prefixes(&self) -> Vec<Option<String>> {
        let mut style_counters: BTreeMap<String, u32> = BTreeMap::new();
        // One `(kind, count)` counter per indent level; returning to a shallower level continues it.
        let mut list_levels: Vec<(ListKind, u32)> = Vec::new();

        self.blocks
            .iter()
            .enumerate()
            .map(|(idx, block)| {
                for style in self.styles.iter() {
                    if let Some(rule) = &style.numbering
                        && rule.reset_on.as_ref() == Some(&block.style)
                    {
                        style_counters.remove(&rule.counter);
                    }
                }

                let indent = match &block.kind {
                    BlockKind::Paragraph { indent_level, .. } => *indent_level,
                    _ => 0,
                };
                let kind = self.effective_list_kind(idx);

                match kind {
                    ListKind::None => {
                        list_levels.clear();
                        None
                    }
                    ListKind::CustomStyle => {
                        list_levels.clear();
                        let def = self.styles.get(&block.style)?;
                        let rule = def.numbering.as_ref()?;
                        let count = style_counters.entry(rule.counter.clone()).or_insert(0);
                        *count += 1;
                        Some(rule.format_label(*count))
                    }
                    ListKind::Bullet | ListKind::Dash | ListKind::Decimal | ListKind::LowerAlpha => {
                        let level = usize::from(indent);
                        list_levels.truncate(level + 1);
                        list_levels.resize(level + 1, (ListKind::None, 0));
                        let slot = &mut list_levels[level];
                        *slot = (kind, if slot.0 == kind { slot.1 + 1 } else { 1 });
                        kind.format_marker(slot.1)
                    }
                }
            })
            .collect()
    }

    fn index_of(&self, id: BlockId) -> Result<usize, CoreError> {
        self.blocks
            .iter()
            .position(|b| b.id == id)
            .ok_or(CoreError::BlockNotFound(id.0))
    }

    fn block_mut(&mut self, id: BlockId) -> Result<&mut Block, CoreError> {
        self.blocks
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or(CoreError::BlockNotFound(id.0))
    }

    fn alloc_block_id(&mut self) -> BlockId {
        let id = BlockId(self.next_block_id);
        self.next_block_id += 1;
        id
    }
}

/// Combining marks and joiners that belong to the preceding base char's word class: UAX #29
/// keeps them with their base, so `cafe\u{301}` is one word, not a word plus a stray accent.
/// Ranges are the common Mn/Me blocks plus variation selectors, emoji modifiers and ZWJ;
/// a char classified here that is really a letter is harmless — it stays a word char either way.
const WORD_JOINER_RANGES: &[(u32, u32)] = &[
    (0x0300, 0x036F), (0x0483, 0x0489), (0x0591, 0x05BD), (0x05BF, 0x05BF),
    (0x05C1, 0x05C2), (0x05C4, 0x05C7), (0x0610, 0x061A), (0x064B, 0x065F),
    (0x0670, 0x0670), (0x06D6, 0x06DC), (0x06DF, 0x06E4), (0x06E7, 0x06E8),
    (0x06EA, 0x06ED), (0x0711, 0x0711), (0x0730, 0x074A), (0x07A6, 0x07B0),
    (0x08D3, 0x08E1), (0x0900, 0x0902), (0x093A, 0x093A), (0x093C, 0x093C),
    (0x0941, 0x0948), (0x094D, 0x094D), (0x0951, 0x0957), (0x0962, 0x0963),
    (0x1AB0, 0x1AFF), (0x1DC0, 0x1DFF), (0x20D0, 0x20F0), (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F), (0x200C, 0x200D), (0x1F3FB, 0x1F3FF), (0xE0100, 0xE01EF),
];

fn is_joiner(c: char) -> bool {
    WORD_JOINER_RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&(c as u32)))
}

/// Per-char word class for `text`: alphanumeric/`_`/joiner, plus any char a joiner follows —
/// an emoji base before a skin-tone modifier is word-class even though it is not alphanumeric.
fn word_flags(text: &str) -> Vec<bool> {
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            c.is_alphanumeric()
                || c == '_'
                || is_joiner(c)
                || chars.get(i + 1).is_some_and(|&next| is_joiner(next))
        })
        .collect()
}

/// One URL-looking span in plain text: byte range plus the href to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlSpan {
    pub start: usize,
    pub end: usize,
    pub href: String,
}

/// Whether `text` (trimmed) reads as a bare URL — the Add-Link href check.
pub fn looks_like_url(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with("http://") && t.len() > 7)
        || (t.starts_with("https://") && t.len() > 8)
        || (t.starts_with("www.") && t.len() > 4 && t[4..].contains('.'))
}

/// Finds URL spans (`http://…`, `https://…`, `www.…`) in `text` for paste autoformat.
/// Trailing sentence punctuation and unbalanced closers are trimmed, the way browsers do.
pub fn find_urls(text: &str) -> Vec<UrlSpan> {
    let mut starts: Vec<usize> = Vec::new();
    for prefix in ["http://", "https://", "www."] {
        starts.extend(text.match_indices(prefix).map(|(i, _)| i));
    }
    starts.sort_unstable();
    let mut out: Vec<UrlSpan> = Vec::new();
    for start in starts {
        // Must begin a token: not glued to a preceding word/path character.
        let before = text[..start].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '/' | '@')) {
            continue;
        }
        if out.last().is_some_and(|prev: &UrlSpan| start < prev.end) {
            continue;
        }
        let rest = &text[start..];
        let mut end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
            .unwrap_or(rest.len());
        // Trim trailing punctuation and closers the span never opened.
        loop {
            let candidate = &rest[..end];
            let last = candidate.chars().next_back();
            let trimmed = match last {
                Some(c) if ".,;:!?".contains(c) => end - c.len_utf8(),
                Some(closer @ (')' | ']' | '}')) => {
                    let opener = match closer {
                        ')' => '(',
                        ']' => '[',
                        _ => '{',
                    };
                    if candidate.matches(closer).count() > candidate.matches(opener).count() {
                        end - 1
                    } else {
                        break;
                    }
                }
                _ => break,
            };
            end = trimmed;
            if end == 0 {
                break;
            }
        }
        let span = &rest[..end];
        let bare_ok = if let Some(stripped) = span.strip_prefix("www.") {
            stripped.contains('.')
        } else if span.starts_with("https://") {
            span.len() > 8
        } else if span.starts_with("http://") {
            span.len() > 7
        } else {
            false
        };
        if !bare_ok || span.is_empty() {
            continue;
        }
        let href = if span.starts_with("www.") {
            format!("https://{span}")
        } else {
            span.to_string()
        };
        out.push(UrlSpan { start, end: start + end, href });
    }
    out
}

/// Finds the previous UTF-8 word boundary before `offset` (for `Ctrl/Alt+Left` and `Ctrl/Alt+Backspace`).
pub fn prev_word_boundary(text: &str, offset: usize) -> usize {
    let clamped = text.floor_char_boundary(offset.min(text.len()));
    if clamped == 0 {
        return 0;
    }
    let slice = &text[..clamped];
    let indices: Vec<usize> = slice.char_indices().map(|(i, _)| i).collect();
    let flags = word_flags(slice);
    let chars: Vec<char> = slice.chars().collect();
    // Skip trailing whitespace, then walk back over the same class.
    let mut end = chars.len();
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if end == 0 {
        return 0;
    }
    let is_word = flags[end - 1];
    let mut start = end - 1;
    while start > 0 {
        let (word, ws) = (flags[start - 1], chars[start - 1].is_whitespace());
        if (is_word && word) || (!is_word && !word && !ws) {
            start -= 1;
        } else {
            break;
        }
    }
    indices[start]
}

/// Finds the next UTF-8 word boundary after `offset` (for `Ctrl/Alt+Right` and `Ctrl/Alt+Delete`).
pub fn next_word_boundary(text: &str, offset: usize) -> usize {
    let clamped = text.floor_char_boundary(offset.min(text.len()));
    if clamped >= text.len() {
        return text.len();
    }
    let slice = &text[clamped..];
    let indices: Vec<usize> = slice.char_indices().map(|(i, _)| i).collect();
    let flags = word_flags(slice);
    let chars: Vec<char> = slice.chars().collect();
    let mut start = 0;
    while start < chars.len() && chars[start].is_whitespace() {
        start += 1;
    }
    if start == chars.len() {
        return text.len();
    }
    let is_word = flags[start];
    let mut end = start;
    while end < chars.len() {
        let (word, ws) = (flags[end], chars[end].is_whitespace());
        if (is_word && word) || (!is_word && !word && !ws) {
            end += 1;
        } else {
            break;
        }
    }
    indices.get(end).map_or(text.len(), |&i| clamped + i)
}

/// Items after replacing joined-text range `[start..end)` (already bounds-clamped) with
/// `replacement`: items before the range and after it keep their text and flags, the head
/// piece of the edited span keeps the first touched item's flag, and every piece split off
/// by a typed/pasted newline starts unticked — the same rule `split_checklist_at` applies.
fn checklist_after_replace(
    old: &[ChecklistItem],
    start: usize,
    end: usize,
    replacement: &str,
) -> Vec<ChecklistItem> {
    if old.is_empty() {
        return replacement
            .split('\n')
            .map(|text| ChecklistItem::new(text.to_string(), false))
            .collect();
    }
    let starts: Vec<usize> = old
        .iter()
        .scan(0usize, |acc, item| {
            let s = *acc;
            *acc += item.text.len() + 1;
            Some(s)
        })
        .collect();
    let start_item = ChecklistBlock::item_at_offset(old, start);
    let end_item = ChecklistBlock::item_at_offset(old, end);
    let local = |item: usize, offset: usize| {
        old[item]
            .text
            .floor_char_boundary(offset.saturating_sub(starts[item]).min(old[item].text.len()))
    };
    let middle = format!(
        "{}{}{}",
        &old[start_item].text[..local(start_item, start)],
        replacement,
        &old[end_item].text[local(end_item, end)..],
    );
    let mut out: Vec<ChecklistItem> = old[..start_item].to_vec();
    for (i, piece) in middle.split('\n').enumerate() {
        out.push(ChecklistItem::new(piece.to_string(), i == 0 && old[start_item].done));
    }
    out.extend(old[end_item + 1..].iter().cloned());
    out
}

/// `(start, end)` for `range` inside `text`: start floors to a char boundary, and a
/// non-empty range's end ceils, so a mid-character range covers every whole character it
/// touches; a pure insert point stays floored (inserts before, never replaces).
fn text_range_bounds(text: &str, range: Range<usize>) -> (usize, usize) {
    let start = text.floor_char_boundary(range.start.min(text.len()));
    let end = if range.end > range.start {
        let clamped = range.end.min(text.len());
        if text.is_char_boundary(clamped) {
            clamped
        } else {
            text.char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(text.len()))
                .find(|&i| i > clamped)
                .unwrap_or(text.len())
        }
    } else {
        text.floor_char_boundary(range.end.min(text.len()))
    };
    (start, end.max(start))
}

/// The smallest char boundary in run coordinates at or after `offset`.
fn ceil_run_boundary(runs: &[InlineRun], offset: usize) -> usize {
    let mut cursor = 0usize;
    for run in runs {
        let end = cursor + run.text.len();
        if offset < end {
            let local = offset - cursor;
            let ceiled = run
                .text
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(run.text.len()))
                .find(|&i| i >= local)
                .unwrap_or(run.text.len());
            return cursor + ceiled;
        }
        cursor = end;
    }
    cursor
}

/// The largest char boundary in run coordinates at or before `offset`.
fn floor_run_boundary(runs: &[InlineRun], offset: usize) -> usize {
    let mut cursor = 0usize;
    for run in runs {
        let end = cursor + run.text.len();
        if offset < end {
            return cursor + run.text.floor_char_boundary(offset - cursor);
        }
        cursor = end;
    }
    cursor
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
                    format: run.format.clone(),
                });
            }
            if !r.is_empty() {
                right.push(InlineRun {
                    text: r.to_string(),
                    format: run.format.clone(),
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
    fn paper_orientation_swaps_once_and_returns() {
        for setup in [PageSetup::US_LETTER, PageSetup::A4] {
            let landscape = setup.oriented(true);
            assert!(landscape.is_landscape());
            assert_eq!((landscape.width_pt, landscape.height_pt), (setup.height_pt, setup.width_pt));
            assert_eq!(landscape.oriented(true), landscape, "choosing the current orientation is a no-op");
            assert_eq!(landscape.oriented(false), setup, "portrait returns to the same paper");
            assert!(!setup.oriented(false).is_landscape());
        }
    }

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

        let q2 = doc.split_block_at(q1, 6)?;
        assert_eq!(doc.blocks[0].plain_text(), "Hello ");
        assert_eq!(doc.blocks[1].plain_text(), "world");
        assert_eq!(doc.blocks[1].style, StyleId::new("question"));

        let a1 = doc.split_block_at(q2, 5)?;
        assert_eq!(doc.blocks[2].style, StyleId::new("answer"));
        assert_eq!(doc.blocks[2].plain_text(), "");

        let merged = doc.merge_with_previous(q2)?;
        assert_eq!(merged, Some((q1, 6)));
        assert_eq!(doc.blocks[0].plain_text(), "Hello world");
        assert_eq!(doc.blocks[1].id, a1);
        Ok(())
    }

    #[test]
    fn empty_range_toggle_never_mutates_whole_paragraph() -> Result<(), CoreError> {
        let mut doc = Document::new("d4", "Format", StyleSet::default_presets());
        let b = doc.push_paragraph("body", "hello bold world")?;

        // Collapsed range is a no-op on existing runs (prevents PowerPoint whole-box bolding)
        doc.toggle_inline_format(b, 6..6, FormatFlag::Bold)?;
        assert!(!doc.format_at(b, 2).bold);
        assert!(!doc.format_at(b, 8).bold);

        // Explicit selection mutates only [6..10]
        doc.toggle_inline_format(b, 6..10, FormatFlag::Bold)?;
        let BlockKind::Paragraph { runs, .. } = &doc.blocks[0].kind else {
            return Ok(());
        };
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "hello ");
        assert!(!runs[0].format.bold);
        assert_eq!(runs[1].text, "bold");
        assert!(runs[1].format.bold);
        assert_eq!(runs[2].text, " world");
        assert!(!runs[2].format.bold);

        // Typing with explicit pending format inserts formatted span cleanly
        let pending = TextFormat {
            italic: true,
            text_rgb: Some(0x7c3aed),
            ..Default::default()
        };
        let caret = doc.replace_range_with_format(b, 16..16, "!", Some(pending))?;
        assert_eq!(caret, 17);
        assert!(doc.format_at(b, 17).italic);
        assert_eq!(doc.format_at(b, 17).text_rgb, Some(0x7c3aed));
        assert!(!doc.format_at(b, 2).italic);
        Ok(())
    }

    #[test]
    fn bullet_and_numbered_lists_continue_and_exit_on_empty_enter() -> Result<(), CoreError> {
        let mut doc = Document::new("d-list", "Lists", StyleSet::default_presets());
        let b1 = doc.push_paragraph("body", "First item")?;
        if let BlockKind::Paragraph { list_override, .. } = &mut doc.blocks[0].kind {
            *list_override = Some(ListKind::Decimal);
        }

        // Enter at end of item 1 creates item 2 with sequential numbering "2.  "
        let b2 = doc.split_block_at(b1, 10)?;
        assert_eq!(
            doc.resolved_prefixes(),
            vec![Some("1.  ".to_string()), Some("2.  ".to_string())]
        );

        // Enter on empty item 2 exits the list cleanly in-place!
        let stayed = doc.split_block_at(b2, 0)?;
        assert_eq!(stayed, b2);
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.effective_list_kind(1), ListKind::None);
        assert_eq!(doc.resolved_prefixes(), vec![Some("1.  ".to_string()), None]);
        Ok(())
    }

    #[test]
    fn table_block_operations_and_cell_editing() -> Result<(), CoreError> {
        let mut doc = Document::new("d-tbl", "Tables", StyleSet::default_presets());
        let _ = doc.push_paragraph("body", "Intro")?;
        let tid = doc.insert_table_after(0, 2, 3, true);
        let caret = doc.replace_table_cell_range(tid, 3, 0..0, "0 0")?;
        assert_eq!(caret, 3);
        assert_eq!(doc.blocks[1].cell_text(0), "Column 1");
        assert_eq!(doc.blocks[1].cell_text(3), "0 0");

        if let BlockKind::Table(tbl) = &mut doc.blocks[1].kind {
            tbl.add_row();
            tbl.add_col();
            assert_eq!((tbl.rows, tbl.cols), (3, 4));
            tbl.remove_row();
            tbl.remove_col();
            assert_eq!((tbl.rows, tbl.cols), (2, 3));
        }
        Ok(())
    }

    #[test]
    fn word_boundary_navigation_table() {
        let text = "each stage: mux_out => D";
        let prev_cases = [
            ("at zero", 0, 0),
            ("from end", text.len(), 23),
            ("across operator", 23, 20),
            ("across word", 19, 12),
            ("across colon", 12, 10),
            ("first word", 4, 0),
        ];
        for (name, from, expected) in prev_cases {
            assert_eq!(prev_word_boundary(text, from), expected, "prev: {name}");
        }

        let next_cases = [
            ("from zero", 0, 4),
            ("skip space into word", 4, 10),
            ("punctuation token", 10, 11),
            ("identifier with underscore", 11, 19),
            ("at end", text.len(), text.len()),
        ];
        for (name, from, expected) in next_cases {
            assert_eq!(next_word_boundary(text, from), expected, "next: {name}");
        }

        // Combining marks and emoji modifiers stay with their base char's word.
        let decomposed = "cafe\u{301} 😀\u{1f3fd} x";
        assert_eq!(prev_word_boundary(decomposed, 4 + "e\u{301}".len() - 1), 0, "accent rides with cafe");
        assert_eq!(next_word_boundary(decomposed, 0), 4 + "e\u{301}".len() - 1, "next stops after the mark");
        let emoji_start = decomposed.find('\u{1f600}');
        assert!(emoji_start.is_some(), "emoji present");
        let emoji_start = emoji_start.unwrap_or(0);
        let emoji_end = emoji_start + "😀\u{1f3fd}".len();
        assert_eq!(next_word_boundary(decomposed, emoji_start), emoji_end, "modifier rides with emoji");
    }

    #[test]
    fn structural_guards_and_table_range_delete_clamp() -> Result<(), CoreError> {
        // Splitting a checklist in an empty document is an error, not a panic.
        let mut empty = Document::new("e", "E", StyleSet::default_presets());
        assert!(empty.split_checklist_at(DocPos::default()).is_err());
        empty.push_paragraph("body", "x")?;
        if let BlockKind::Checklist(list) = &mut empty.blocks[0].kind {
            let _ = list;
        }
        empty.blocks[0].kind = BlockKind::Checklist(ChecklistBlock { items: Vec::new() });
        assert!(empty.split_checklist_at(DocPos::default()).is_err(), "item-less checklist");

        // A mid-character range removes the whole characters it touches; a pure insert
        // point inside a character inserts before it.
        let mut d = Document::new("m", "M", StyleSet::default_presets());
        let p = d.push_paragraph("body", "éé")?;
        d.replace_range(p, 1..3, "")?;
        assert_eq!(d.blocks[0].plain_text(), "", "touched chars removed whole");
        let p2 = d.push_paragraph("body", "é")?;
        d.replace_range(p2, 1..1, "x")?;
        assert_eq!(d.blocks[1].plain_text(), "xé", "insert point floors");

        // Copying a mid-character paragraph range extracts every touched char, like
        // every other block kind's bounds() slice (the paragraph arm floored its end).
        let mut m2 = Document::new("m2", "M2", StyleSet::default_presets());
        m2.push_paragraph("body", "éé")?;
        let copied = m2.extract_doc_blocks(DocPos::at(0, 1), DocPos::at(0, 3));
        assert_eq!(copied[0].plain_text(), "éé", "extract covers both touched chars");

        // The non-paragraph arms share the rule: a mid-character range end ceils (the
        // paragraph comment claims they do — code blocks and table cells floored instead,
        // leaving the second touched character behind).
        let code = d.push_code_block("rust", "éé", false)?;
        d.replace_range(code, 1..3, "")?;
        assert_eq!(d.blocks[2].plain_text(), "", "code: touched chars removed whole");
        let cell_tbl = d.insert_table_after(2, 1, 1, false);
        d.replace_table_cell_range(cell_tbl, 0, 0..4, "éé")?;
        d.replace_table_cell_range(cell_tbl, 0, 1..3, "")?;
        assert_eq!(d.blocks[3].cell_text(0), "", "table cell: touched chars removed whole");

        // Same-table range delete clamps phantom cells instead of wiping the last cell
        // past the selection.
        let mut t = Document::new("t", "T", StyleSet::default_presets());
        let _ = t.push_paragraph("body", "x")?;
        let tbl = t.insert_table_after(0, 1, 2, false);
        t.replace_table_cell_range(tbl, 0, 0..8, "A")?;
        t.replace_table_cell_range(tbl, 1, 0..8, "BB")?;
        t.delete_doc_range(DocPos::cell(1, 0, 0), DocPos::cell(1, 5, 1));
        let block = &t.blocks[1];
        assert_eq!(block.cell_text(0), "", "first cell cleared");
        assert_eq!(block.cell_text(1), "B", "last cell keeps text past the clamped offset");

        // A phantom cell index (stale caret after remove_col) must not edit the last cell
        // when named directly; the caret path clamps to the last cell and reports it back.
        t.replace_table_cell_range(tbl, 5, 0..0, "X")?;
        assert_eq!(t.blocks[1].cell_text(0), "", "phantom cell: first cell untouched");
        assert_eq!(t.blocks[1].cell_text(1), "B", "phantom cell: last cell untouched");
        let caret = t.replace_in_unit(DocPos::cell(1, 5, 0), 0..0, "Y", None);
        assert_eq!(caret, DocPos::cell(1, 1, 1), "caret path clamps to the last cell");
        assert_eq!(t.blocks[1].cell_text(1), "YB");
        Ok(())
    }

    #[test]
    fn rich_paste_preserves_kinds_formatting_and_fills_tables() -> Result<(), CoreError> {
        // Source: heading para (styled runs), code block, 2x2 table.
        let mut src = Document::new("s", "S", StyleSet::default_presets());
        src.push_paragraph("heading-1", "Title words")?;
        src.mutate_format_doc_range(DocPos::at(0, 0), DocPos::at(0, 5), |f| {
            f.bold = true;
            f.text_rgb = Some(0xFF0000);
        });
        src.push_code_block("rust", "fn a() {}", true)?;
        let t = src.insert_table_after(1, 2, 2, true);
        src.replace_table_cell_range(t, 0, 0..8, "H1")?;
        src.replace_table_cell_range(t, 3, 0..8, "last")?;

        let blocks = src.extract_doc_blocks(DocPos::default(), src.end_pos(2));
        assert_eq!(blocks.len(), 3, "heading + code + table");
        assert!(matches!(blocks[0].kind, BlockKind::Paragraph { .. }));
        assert!(matches!(blocks[1].kind, BlockKind::Code(_)));
        assert!(matches!(blocks[2].kind, BlockKind::Table(_)));

        // Paste mid-paragraph: the heading merges into the left half keeping its runs'
        // formatting, the code/table land whole, the right half survives after them.
        let mut dst = Document::new("d", "D", StyleSet::default_presets());
        dst.push_paragraph("body", "before | after")?;
        let caret = dst.insert_blocks_at(DocPos::at(0, 9), blocks.clone());
        assert_eq!(dst.blocks.len(), 4, "merged para + code + table + remainder");
        assert_eq!(dst.blocks[0].plain_text(), "before | Title words");
        assert_eq!(dst.blocks[0].style.as_str(), "body", "host paragraph keeps its style");
        if let BlockKind::Paragraph { runs, .. } = &dst.blocks[0].kind {
            let titled = runs.iter().find(|r| r.text.contains("Title"));
            assert!(titled.is_some(), "title run");
            if let Some(titled) = titled {
                assert!(titled.format.bold && titled.format.text_rgb == Some(0xFF0000), "run formatting survives: {:?}", titled.format);
            }
        }
        assert!(matches!(dst.blocks[1].kind, BlockKind::Code(_)));
        assert!(matches!(dst.blocks[2].kind, BlockKind::Table(_)));
        assert_eq!(dst.blocks[3].plain_text(), "after");
        assert_eq!(caret.block_idx, 2, "caret after the pasted table");
        assert_eq!(caret, DocPos::cell(2, 3, 4), "caret ends in the table's last cell, past its text");

        // Exactly two pasted paragraphs mid-paragraph: the first joins the left half, the
        // last joins the right half — the tail must not be left as its own block.
        let mut src2 = Document::new("s2", "S2", StyleSet::default_presets());
        src2.push_paragraph("body", "X")?;
        src2.push_paragraph("body", "Y")?;
        let pair = src2.extract_doc_blocks(DocPos::default(), src2.end_pos(1));
        let mut host2 = Document::new("h2", "H2", StyleSet::default_presets());
        host2.push_paragraph("body", "before | after")?;
        let caret2 = host2.insert_blocks_at(DocPos::at(0, 9), pair);
        assert_eq!(host2.blocks.len(), 2, "two-paragraph paste merges both ends");
        assert_eq!(host2.blocks[0].plain_text(), "before | X");
        assert_eq!(host2.blocks[1].plain_text(), "Yafter");
        assert_eq!(caret2, DocPos::at(1, 1));

        // The same table pasted onto a 1x1 cell grows and fills it (spreadsheet paste).
        let mut host = Document::new("h", "H", StyleSet::default_presets());
        host.push_paragraph("body", "x")?;
        host.insert_table_after(0, 1, 1, false);
        let table_block = blocks[2].clone();
        host.insert_blocks_at(DocPos::cell(1, 0, 0), vec![table_block]);
        if let BlockKind::Table(h) = &host.blocks[1].kind {
            assert_eq!((h.rows, h.cols), (2, 2), "table grew to fit");
            assert_eq!(h.cell_text(0), "H1");
            assert_eq!(h.cell_text(3), "last");
        } else {
            return Err(CoreError::InvalidDocument("host lost its table"));
        }

        // External TSV into a cell fills across/down; into a paragraph it stays plain lines.
        let mut sheet = Document::new("t", "T", StyleSet::default_presets());
        sheet.push_paragraph("body", "x")?;
        sheet.insert_table_after(0, 1, 1, false);
        sheet.insert_paste_text(DocPos::cell(1, 0, 0), "a\tb\nc\td");
        if let BlockKind::Table(h) = &sheet.blocks[1].kind {
            assert_eq!((h.rows, h.cols), (2, 2));
            assert_eq!(h.cell_text(0), "a");
            assert_eq!(h.cell_text(1), "b");
            assert_eq!(h.cell_text(2), "c");
            assert_eq!(h.cell_text(3), "d");
        } else {
            return Err(CoreError::InvalidDocument("sheet lost its table"));
        }
        let mut plain = Document::new("p", "P", StyleSet::default_presets());
        plain.push_paragraph("body", "one")?;
        plain.insert_paste_text(DocPos::at(0, 3), "a\tb\nc");
        assert!(plain.blocks.iter().any(|b| b.plain_text().contains("a\tb")), "tabs stay literal in paragraphs: {:?}", plain.blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>());

        // Single-block pastes honour the caret too: a paragraph pasted into a code block
        // merges its text at the caret instead of landing as a new block after it.
        let mut src3 = Document::new("s3", "S3", StyleSet::default_presets());
        src3.push_paragraph("body", "X")?;
        let para_block = src3.extract_doc_blocks(DocPos::default(), src3.end_pos(0));
        let mut code_host = Document::new("ch", "CH", StyleSet::default_presets());
        code_host.push_code_block("rust", "let a;", false)?;
        let caret3 = code_host.insert_blocks_at(DocPos::at(0, 4), para_block);
        assert_eq!(code_host.blocks.len(), 1, "no new block after the code");
        assert_eq!(code_host.blocks[0].plain_text(), "let Xa;");
        assert_eq!(caret3, DocPos::at(0, 5));

        // A checklist pasted mid-paragraph splits the paragraph at the caret and lands
        // between the halves (the multi-block path's semantics), not after the whole.
        let mut src4 = Document::new("s4", "S4", StyleSet::default_presets());
        src4.push_paragraph("body", "Intro")?;
        src4.insert_checklist_after(0, vec![ChecklistItem::new("task", false)]);
        let list_block = vec![src4.blocks[1].clone()];
        let mut host4 = Document::new("h4", "H4", StyleSet::default_presets());
        host4.push_paragraph("body", "before | after")?;
        let caret4 = host4.insert_blocks_at(DocPos::at(0, 9), list_block);
        assert_eq!(host4.blocks.len(), 3, "left half + checklist + right half");
        assert_eq!(host4.blocks[0].plain_text(), "before | ");
        assert!(matches!(host4.blocks[1].kind, BlockKind::Checklist(_)));
        assert_eq!(host4.blocks[2].plain_text(), "after");
        assert_eq!(caret4, DocPos::at(1, 4));
        Ok(())
    }

    #[test]
    fn url_detection_and_linkify_table() -> Result<(), CoreError> {
        let cases: &[(&str, Vec<(&str, &str)>)] = &[
            ("see https://example.com/a?b=1 end", vec![("https://example.com/a?b=1", "https://example.com/a?b=1")]),
            ("visit www.docs.org now", vec![("www.docs.org", "https://www.docs.org")]),
            ("(https://x.io/p)", vec![("https://x.io/p", "https://x.io/p")]),
            ("go to https://x.io/p.", vec![("https://x.io/p", "https://x.io/p")]),
            ("mail me@www.example.com or http://a.b", vec![("http://a.b", "http://a.b")]),
            ("no links here", vec![]),
            ("bare http:// and www. die", vec![]),
            ("two www.a.b and https://c.d/e,", vec![("www.a.b", "https://www.a.b"), ("https://c.d/e", "https://c.d/e")]),
        ];
        for (text, expected) in cases {
            let found = find_urls(text);
            let got: Vec<(&str, &str)> = found
                .iter()
                .map(|u| (&text[u.start..u.end], u.href.as_str()))
                .collect();
            assert_eq!(got, *expected, "find_urls({text:?})");
        }
        assert!(looks_like_url(" https://x.io "));
        assert!(looks_like_url("www.a.b"));
        assert!(!looks_like_url("www.example"));
        assert!(!looks_like_url("just words"));

        // Linkify tags only the pasted range; set_link/link_at round-trip the target.
        let mut d = Document::new("l", "L", StyleSet::default_presets());
        let p = d.push_paragraph("body", "go https://x.io/p see www.a.b end")?;
        d.linkify_block_range(p, 3..17);
        assert_eq!(d.link_at(DocPos::at(0, 5)).as_deref(), Some("https://x.io/p"));
        assert_eq!(d.link_at(DocPos::at(0, 24)), None, "outside the linkified range");
        d.set_link_doc_range(DocPos::at(0, 22), DocPos::at(0, 29), Some("https://www.a.b".to_string()));
        assert_eq!(d.link_at(DocPos::at(0, 24)).as_deref(), Some("https://www.a.b"));
        d.set_link_doc_range(DocPos::at(0, 22), DocPos::at(0, 29), None);
        assert_eq!(d.link_at(DocPos::at(0, 24)), None, "removed");
        Ok(())
    }

    #[test]
    fn toc_entries_derive_from_outline_levels() -> Result<(), CoreError> {
        let mut d = Document::new("toc", "T", StyleSet::default_presets());
        d.push_paragraph("title", "My Report")?;
        d.push_paragraph("heading-1", "Alpha")?;
        d.push_paragraph("body", "intro text")?;
        d.push_paragraph("heading-2", "Beta section")?;
        d.push_paragraph("heading-3", "Gamma detail")?;
        // A custom style cloned from heading-2 outlines at level 2 with no extra wiring.
        let custom = d.styles.create_custom("Section Head", &StyleId::new("heading-2"))?;
        d.push_paragraph(custom.as_str(), "Delta custom")?;

        // Presets carry levels; body/title do not appear.
        assert_eq!(d.styles.outline_level_of(&StyleId::new("heading-1")), Some(1));
        assert_eq!(d.styles.outline_level_of(&custom), Some(2));
        assert_eq!(d.styles.outline_level_of(&StyleId::new("body")), None);
        assert_eq!(d.styles.outline_level_of(&StyleId::new("title")), None);

        let toc = TocBlock { max_level: 2, show_page_numbers: true };
        let pages: std::collections::BTreeMap<usize, usize> = [(1, 0), (3, 2), (5, 4)].into_iter().collect();
        let entries = d.toc_entries(&toc, &|idx| pages.get(&idx).copied());
        let got: Vec<(u8, &str, Option<usize>)> = entries.iter().map(|e| (e.level, e.text.as_str(), e.page)).collect();
        assert_eq!(
            got,
            vec![
                (1, "Alpha", Some(0)),
                (2, "Beta section", Some(2)),
                (2, "Delta custom", Some(4)),
            ],
            "level 3 filtered by max_level=2, custom heading included"
        );
        assert_eq!(entries[0].line(true), "Alpha 1");
        assert_eq!(entries[1].line(true), "   Beta section 3");
        assert_eq!(entries[1].line(false), "   Beta section");

        // The block stores no entries: legends stay live as headings change.
        d.set_block_style(d.blocks[1].id, StyleId::new("body"))?;
        let entries = d.toc_entries(&toc, &|_| None);
        assert_eq!(entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), vec!["Beta section", "Delta custom"]);
        Ok(())
    }

    #[test]
    fn cross_paragraph_extract_and_delete_merges_cleanly() -> Result<(), CoreError> {
        let mut doc = Document::new("d6", "Multi", StyleSet::default_presets());
        let _ = doc.push_paragraph("body", "Alpha beta")?;
        let _ = doc.push_paragraph("body", "Middle line")?;
        let _ = doc.push_paragraph("body", "Gamma delta")?;

        let a = DocPos::at(0, 6);
        let b = DocPos::at(2, 6);
        assert_eq!(doc.extract_doc_range(a, b), "beta\nMiddle line\nGamma ");

        let caret = doc.delete_doc_range(a, b);
        assert_eq!(caret, DocPos::at(0, 6));
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].plain_text(), "Alpha delta");
        Ok(())
    }

    #[test]
    fn table_span_extract_and_delete_are_per_cell() -> Result<(), CoreError> {
        let mut d = Document::new("t", "T", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "Alpha")?;
        let t = d.insert_table_after(0, 1, 2, false);
        let _ = d.replace_table_cell_range(t, 0, 0..0, "cellzero");
        let _ = d.replace_table_cell_range(t, 1, 0..0, "cellone");
        let _ = d.push_paragraph("body", "TailPara")?;

        // Extract slices each covered cell from its own offset, never the joined table text.
        assert_eq!(
            d.extract_doc_range(DocPos::cell(1, 0, 4), DocPos::cell(1, 1, 4)),
            "zero\ncell"
        );
        assert_eq!(d.extract_doc_range(DocPos::at(0, 2), DocPos::cell(1, 0, 4)), "pha\ncell");

        // Deleting across the table clears the covered cell text and keeps coherent blocks.
        let mut d2 = d.clone();
        let caret = d2.delete_doc_range(DocPos::cell(1, 0, 4), DocPos::at(2, 4));
        assert_eq!(caret, DocPos::cell(1, 0, 4));
        assert_eq!(d2.blocks[1].cell_text(0), "cell");
        assert_eq!(d2.blocks[1].cell_text(1), "", "a fully covered cell is cleared");
        assert_eq!(d2.blocks[2].plain_text(), "Para");
        assert_eq!(d2.blocks.len(), 3);

        // Paragraph into the middle of the table clears the covered cells too.
        let mut d3 = d.clone();
        let _ = d3.delete_doc_range(DocPos::at(0, 2), DocPos::cell(1, 1, 4));
        assert_eq!(d3.blocks[0].plain_text(), "Al");
        assert_eq!(d3.blocks[1].cell_text(0), "");
        assert_eq!(d3.blocks[1].cell_text(1), "one");
        Ok(())
    }

    #[test]
    fn style_list_backspace_unbullets_first_and_code_blocks_join() -> Result<(), CoreError> {
        // A Body style carrying a list: first Backspace at column 0 un-bullets, second merges.
        let mut d = Document::new("s", "S", StyleSet::default_presets());
        d.styles.upsert(StyleDef {
            list_kind: ListKind::Bullet,
            ..StyleDef::body()
        });
        let _ = d.push_paragraph("body", "one")?;
        let _ = d.push_paragraph("body", "two")?;
        let id2 = d.blocks[1].id;
        assert_eq!(d.merge_with_previous(id2)?, Some((id2, 0)));
        assert_eq!(d.blocks.len(), 2, "un-bullets before joining");
        assert_eq!(d.merge_with_previous(id2)?, Some((d.blocks[0].id, 3)));
        assert_eq!(d.blocks[0].plain_text(), "onetwo");

        // Deleting across two code blocks (and the paragraph between) leaves one code block.
        let mut d = Document::new("c", "C", StyleSet::default_presets());
        let _ = d.push_code_block("rust", "AAAA", false)?;
        let _ = d.push_paragraph("body", "middle")?;
        let _ = d.push_code_block("rust", "BBBB", false)?;
        let _ = d.delete_doc_range(DocPos::at(0, 2), DocPos::at(2, 2));
        assert_eq!(d.blocks.len(), 1);
        assert_eq!(d.blocks[0].plain_text(), "AABB");
        Ok(())
    }

    #[test]
    fn validate_rejects_bad_image_geometry() -> Result<(), CoreError> {
        let mut d = Document::new("v", "V", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "x")?;
        let good = crate::ImageBlock {
            asset_id: "f".into(),
            alt_text: "cap".into(),
            intrinsic: crate::ImageDimensions { width_px: 10, height_px: 10 },
            display_width_pt: 10.0,
            display_height_pt: 10.0,
            visual: Default::default(),
            align: Default::default(),
            crop: Default::default(),
            page_break_before: false,
            asset_bytes: Vec::new(),
            asset_format: String::new(),
        };
        type MutCase = (&'static str, fn(&mut crate::ImageBlock));
        let cases: [MutCase; 3] = [
            ("zero intrinsic", |i| i.intrinsic.width_px = 0),
            ("NaN display width", |i| i.display_width_pt = f32::NAN),
            ("negative display height", |i| i.display_height_pt = -5.0),
        ];
        for (name, mutate) in cases {
            let mut bad = good.clone();
            mutate(&mut bad);
            let mut doc = d.clone();
            doc.insert_image_after(0, bad);
            assert!(doc.validate_for_editing().is_err(), "case: {name}");
        }
        d.insert_image_after(0, good);
        assert!(d.validate_for_editing().is_ok());
        Ok(())
    }

    fn set_list(doc: &mut Document, idx: usize, kind: ListKind, indent: u8) {
        if let BlockKind::Paragraph {
            list_override,
            indent_level,
            ..
        } = &mut doc.blocks[idx].kind
        {
            *list_override = Some(kind);
            *indent_level = indent;
        }
    }

    #[test]
    fn format_flag_toggle_table() {
        use CharacterStyle as C;
        use FormatFlag as F;
        // (name, starting format, flag, expected `has` after one toggle, expected char style)
        let cases = [
            ("plain gains bold", TextFormat::default(), F::Bold, true, C::None),
            (
                "strong loses bold and its character style",
                TextFormat { char_style: C::Strong, ..Default::default() },
                F::Bold,
                false,
                C::None,
            ),
            (
                "emphasis loses italic",
                TextFormat { char_style: C::Emphasis, ..Default::default() },
                F::Italic,
                false,
                C::None,
            ),
            (
                "code character style loses inline code",
                TextFormat { char_style: C::Code, ..Default::default() },
                F::InlineCode,
                false,
                C::None,
            ),
            (
                "unrelated flag keeps the character style",
                TextFormat { char_style: C::Strong, ..Default::default() },
                F::Underline,
                true,
                C::Strong,
            ),
            (
                "bold bool and strong both cleared",
                TextFormat { bold: true, char_style: C::Strong, ..Default::default() },
                F::Bold,
                false,
                C::None,
            ),
        ];
        for (name, mut fmt, flag, has, style) in cases {
            fmt.toggle(flag);
            assert_eq!((fmt.has(flag), fmt.char_style), (has, style), "case: {name}");
        }
    }

    #[test]
    fn multi_block_toggle_is_one_decision() -> Result<(), CoreError> {
        let mut doc = Document::new("mt", "Toggle", StyleSet::default_presets());
        let a = doc.push_paragraph("body", "alpha")?;
        let b = doc.push_paragraph("body", "beta")?;
        doc.toggle_inline_format(a, 0..5, FormatFlag::Bold)?;
        // Mixed selection (bold + plain) becomes bold everywhere instead of inverting each block.
        doc.toggle_format_doc_range(DocPos::at(0, 0), DocPos::at(1, 4), FormatFlag::Bold);
        assert!(doc.format_at(a, 2).bold && doc.format_at(b, 2).bold);
        // Uniformly bold selection clears everywhere.
        doc.toggle_format_doc_range(DocPos::at(1, 4), DocPos::at(0, 0), FormatFlag::Bold);
        assert!(!doc.format_at(a, 2).bold && !doc.format_at(b, 2).bold);

        // The decision reads the same whole characters the mutation touches: a
        // mid-character range over bold+plain éé is mixed, so it sets bold everywhere
        // instead of seeing only the first (bold) char and clearing both.
        let mut doc2 = Document::new("mt2", "Toggle2", StyleSet::default_presets());
        let e = doc2.push_paragraph("body", "éé")?;
        doc2.toggle_inline_format(e, 0..2, FormatFlag::Bold)?;
        doc2.toggle_format_doc_range(DocPos::at(0, 1), DocPos::at(0, 3), FormatFlag::Bold);
        assert!(doc2.format_at(e, 0).bold && doc2.format_at(e, 2).bold, "mixed mid-char range sets bold everywhere");
        Ok(())
    }

    #[test]
    fn range_delete_merges_into_list_items() -> Result<(), CoreError> {
        let mut doc = Document::new("rd", "Delete", StyleSet::default_presets());
        doc.push_paragraph("body", "Head text")?;
        doc.push_paragraph("body", "bullet tail")?;
        set_list(&mut doc, 1, ListKind::Bullet, 2);
        let caret = doc.delete_doc_range(DocPos::at(0, 4), DocPos::at(1, 6));
        assert_eq!(caret, DocPos::at(0, 4));
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].plain_text(), "Head tail");
        Ok(())
    }

    #[test]
    fn backspace_outdents_before_joining() -> Result<(), CoreError> {
        let mut doc = Document::new("bs", "Backspace", StyleSet::default_presets());
        doc.push_paragraph("body", "one")?;
        let item = doc.push_paragraph("body", "two")?;
        set_list(&mut doc, 1, ListKind::Decimal, 1);
        let steps = [
            ("outdent", Some((item, 0)), 2, ListKind::Decimal),
            ("drop marker", Some((item, 0)), 2, ListKind::None),
        ];
        for (name, expected, blocks, list) in steps {
            assert_eq!(doc.merge_with_previous(item)?, expected, "step: {name}");
            assert_eq!(doc.blocks.len(), blocks, "step: {name}");
            assert_eq!(doc.effective_list_kind(1), list, "step: {name}");
        }
        let first = doc.blocks[0].id;
        assert_eq!(doc.merge_with_previous(item)?, Some((first, 3)));
        assert_eq!(doc.blocks[0].plain_text(), "onetwo");
        Ok(())
    }

    #[test]
    fn nested_list_numbering_table() -> Result<(), CoreError> {
        // (name, (kind, indent) per paragraph, expected marker per paragraph)
        type Case<'a> = (&'a str, &'a [(ListKind, u8)], &'a [Option<&'a str>]);
        let cases: [Case; 4] = [
            (
                "outer list continues after a nested level",
                &[(ListKind::Decimal, 0), (ListKind::LowerAlpha, 1), (ListKind::LowerAlpha, 1), (ListKind::Decimal, 0)],
                &[Some("1.  "), Some("a)  "), Some("b)  "), Some("2.  ")],
            ),
            (
                "re-entering a nested level restarts it",
                &[(ListKind::Decimal, 0), (ListKind::Decimal, 1), (ListKind::Decimal, 0), (ListKind::Decimal, 1)],
                &[Some("1.  "), Some("1.  "), Some("2.  "), Some("1.  ")],
            ),
            (
                "a plain paragraph ends the list",
                &[(ListKind::Decimal, 0), (ListKind::None, 0), (ListKind::Decimal, 0)],
                &[Some("1.  "), None, Some("1.  ")],
            ),
            (
                "switching kind at a level restarts",
                &[(ListKind::Decimal, 0), (ListKind::Bullet, 0), (ListKind::Decimal, 0)],
                &[Some("1.  "), Some("•  "), Some("1.  ")],
            ),
        ];
        for (name, items, expected) in cases {
            let mut doc = Document::new("nl", "Lists", StyleSet::default_presets());
            for (i, (kind, indent)) in items.iter().enumerate() {
                doc.push_paragraph("body", "x")?;
                set_list(&mut doc, i, *kind, *indent);
            }
            let got = doc.resolved_prefixes();
            let expected: Vec<Option<String>> = expected.iter().map(|e| e.map(str::to_string)).collect();
            assert_eq!(got, expected, "case: {name}");
        }
        Ok(())
    }

    #[test]
    fn band_field_resolution_table() {
        let cases = [
            ("page and total", "Page {page} of {total}", "Page 3 of 7"),
            ("title", "{title} — draft", "Spec — draft"),
            ("literal page text is never rewritten", "Page 1 summary", "Page 1 summary"),
            ("unknown token kept", "{date}", "{date}"),
            ("empty cell", "", ""),
        ];
        for (name, raw, expected) in cases {
            let band = ThreeColumnBand {
                left: raw.to_string(),
                ..Default::default()
            };
            assert_eq!(band.resolved_cells(3, 7, "Spec")[0], expected, "case: {name}");
        }
    }

    #[test]
    fn style_normalization_keeps_every_block_valid() -> Result<(), CoreError> {
        let mut doc = Document::sample_assignment();
        let question = StyleId::new("question");
        // Applying a plain style set orphans Question/Answer blocks; they fall back to Body.
        doc.apply_style_set(StyleSet::default_presets());
        assert!(doc.blocks.iter().all(|b| doc.styles.get(&b.style).is_some()));
        assert!(doc.blocks.iter().all(|b| b.style != question));

        // A set missing Body entirely gets Body restored.
        let body = StyleId::new("body");
        let mut bare = Document::new("b", "Bare", StyleSet::default_presets());
        bare.push_paragraph("body", "x")?;
        if let Some(def) = bare.styles.get_mut(&body) {
            def.built_in = false;
        }
        bare.styles.remove(&body)?;
        bare.normalize_styles();
        assert!(bare.styles.get(&body).is_some());
        assert_eq!(bare.blocks[0].style, body);

        // Deleting a custom style re-points its blocks at Body; built-ins refuse.
        let mut qa = Document::sample_assignment();
        qa.delete_style(&question)?;
        assert!(qa.blocks.iter().all(|b| qa.styles.get(&b.style).is_some()));
        assert_eq!(
            qa.delete_style(&StyleId::new("body")),
            Err(CoreError::CannotDeleteBuiltInStyle("body".into()))
        );
        Ok(())
    }

    #[test]
    fn checklist_split_toggle_and_typing_preserve_done_flags() -> Result<(), CoreError> {
        let mut doc = Document::new("cl", "Checklist", StyleSet::default_presets());
        doc.push_paragraph("body", "Intro")?;
        let id = doc.insert_checklist_after(
            0,
            vec![ChecklistItem::new("alpha", true), ChecklistItem::new("beta", false)],
        );
        assert_eq!(doc.blocks[1].plain_text(), "alpha\nbeta");

        // Toggle by item index.
        assert!(doc.toggle_checklist_item(id, 1)?);

        // Enter inside "beta" (joined offset 8 = local 2) splits it; the tail is unticked.
        let caret = doc.split_checklist_at(DocPos::at(1, 8))?;
        assert_eq!(caret, DocPos::at(1, 9));
        let BlockKind::Checklist(list) = &doc.blocks[1].kind else {
            return Err(CoreError::InvalidDocument("expected checklist"));
        };
        let got: Vec<(&str, bool)> = list.items.iter().map(|i| (i.text.as_str(), i.done)).collect();
        assert_eq!(got, vec![("alpha", true), ("be", true), ("ta", false)]);

        // Typing into a done item keeps it done (joined-text editing, flags by position).
        doc.replace_range(id, 0..5, "ALPHA")?;
        let BlockKind::Checklist(list) = &doc.blocks[1].kind else {
            return Err(CoreError::InvalidDocument("expected checklist"));
        };
        assert_eq!((list.items[0].text.as_str(), list.items[0].done), ("ALPHA", true));

        // A newline inserted inside a done item starts an unticked item (like Enter) and
        // must not shuffle the following item's flag onto the new empty one.
        let mut doc2 = Document::new("cl2", "Checklist 2", StyleSet::default_presets());
        doc2.push_paragraph("body", "Intro")?;
        let id2 = doc2.insert_checklist_after(
            0,
            vec![ChecklistItem::new("alpha", true), ChecklistItem::new("beta", true)],
        );
        doc2.replace_range(id2, 5..5, "\n")?;
        let BlockKind::Checklist(list2) = &doc2.blocks[1].kind else {
            return Err(CoreError::InvalidDocument("expected checklist"));
        };
        let got2: Vec<(&str, bool)> = list2.items.iter().map(|i| (i.text.as_str(), i.done)).collect();
        assert_eq!(got2, vec![("alpha", true), ("", false), ("beta", true)]);

        // split_block_at on a checklist reports the block the caret actually landed in:
        // splitting an empty middle item exits to a new paragraph after the checklist.
        let mut doc3 = Document::new("cl3", "Checklist 3", StyleSet::default_presets());
        doc3.push_paragraph("body", "Intro")?;
        let id3 = doc3.insert_checklist_after(
            0,
            vec![
                ChecklistItem::new("a", false),
                ChecklistItem::new("", false),
                ChecklistItem::new("b", false),
            ],
        );
        let made = doc3.split_block_at(id3, 2)?;
        assert_ne!(made, id3, "the returned id is the new paragraph, not the checklist");
        assert!(matches!(doc3.blocks[2].kind, BlockKind::Paragraph { .. }));
        assert_eq!(made, doc3.blocks[2].id);

        // Enter at the end of the last item starts a new empty one; Enter on it exits.
        let end = doc.blocks[1].plain_text().len();
        doc.split_checklist_at(DocPos::at(1, end))?;
        let end = doc.blocks[1].plain_text().len();
        let caret = doc.split_checklist_at(DocPos::at(1, end))?;
        assert_eq!(caret.block_idx, 2, "empty-item Enter leaves the checklist");
        assert!(matches!(doc.blocks[2].kind, BlockKind::Paragraph { .. }));
        Ok(())
    }
}
