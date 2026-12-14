//! Multi-page paginated Word-Processor canvas (`DocumentCanvas`) with flat visual-line navigation.
//!
//! Renders physical pages (`US Letter` / `A4` scaled by zoom) with 3-column headers & footers on
//! every page, mid-paragraph line-level page breaks, character-level inline formatting, bulleted
//! & numbered lists, inline-editable tables, syntax-highlighted code blocks, and predictable images.

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use everyword_core::{
    Block, BlockKind, CharacterStyle, DocPos, FormatFlag, Document, FontWeight, HeaderFooter, ImageVisualKind,
    InlineRun, StyleDef, TextAlign as CoreAlign, highlight_code_line_for,
};
use parallax::gpui::{
    App, BorderStyle, Bounds, ContentMask, CornerShape, CursorStyle, Hitbox, HitboxBehavior, Corners, Edges, Element, ElementId, ElementInputHandler,
    Entity, FocusHandle, Font, FontStyle, FontWeight as GpuiFontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, PathBuilder, Pixels, Point, SharedString, ShapedLine, Size,
    StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, hsla, point, px, quad,
    rgb, size, transparent_black,
};

use crate::theme::{ChromeColors, Grid, SHEET_EDGE_ALPHA, SHEET_SHADOWS};
use crate::{BandSlot, CaretReveal, EditTarget, EditorShell};

/// Installed system fonts resolved once at startup for zero-fallback shaping and Font `Select`.
#[derive(Debug, Clone)]
pub struct FontCatalog {
    pub serif: SharedString,
    pub sans: SharedString,
    pub mono: SharedString,
    /// `(canonical_key, display_label)` pairs offered in the Inspector Font dropdown.
    pub choices: Arc<[(String, String)]>,
}

impl FontCatalog {
    pub fn resolve(cx: &App) -> Self {
        const SERIF_CANDIDATES: &[&str] = &[
            "Times New Roman",
            "Liberation Serif",
            "Noto Serif",
            "DejaVu Serif",
            "Georgia",
            "FreeSerif",
        ];
        const SANS_CANDIDATES: &[&str] = &[
            "Inter",
            "SF Pro Text",
            "Segoe UI",
            "Noto Sans",
            "Ubuntu",
            "DejaVu Sans",
            "Liberation Sans",
        ];
        const MONO_CANDIDATES: &[&str] = &[
            "JetBrains Mono",
            "Source Code Pro",
            "SF Mono",
            "Cascadia Code",
            "Fira Code",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
        ];

        let installed = cx.text_system().all_font_names();
        let text_system = cx.text_system();
        // Prefer a family whose Bold resolves to a different face than its Regular, so bold text
        // never silently renders Regular. A static Regular-only family fails this; a variable
        // font passes (Parallax 0.7 gives each `wght` instance its own face).
        let has_real_bold = |name: &str| {
            let regular = Font {
                family: SharedString::from(name.to_string()),
                ..Default::default()
            };
            let bold = Font {
                weight: GpuiFontWeight::BOLD,
                ..regular.clone()
            };
            text_system.resolve_font(&regular) != text_system.resolve_font(&bold)
        };
        let pick = |candidates: &[&str], fallback: &str| -> SharedString {
            let present: Vec<&str> = candidates
                .iter()
                .copied()
                .filter(|name| installed.iter().any(|f| f == name))
                .collect();
            present
                .iter()
                .find(|name| has_real_bold(name))
                .or(present.first())
                .map(|name| SharedString::from(name.to_string()))
                .or_else(|| installed.first().cloned().map(SharedString::from))
                .unwrap_or_else(|| SharedString::from(fallback))
        };

        let serif = pick(SERIF_CANDIDATES, "Noto Serif");
        let sans = pick(SANS_CANDIDATES, "Noto Sans");
        let mono = pick(MONO_CANDIDATES, "Noto Sans Mono");

        let mut choices = vec![
            ("Serif".to_string(), "Serif".to_string()),
            ("Sans".to_string(), "Sans".to_string()),
            ("Monospace".to_string(), "Monospace".to_string()),
        ];

        let mut families = installed;
        families.sort_unstable();
        families.dedup();
        choices.extend(
            families.into_iter()
                .filter(|name| !matches!(name.as_str(), "Serif" | "Sans" | "Monospace" | "System"))
                .map(|name| (name.clone(), name)),
        );

        Self {
            serif,
            sans,
            mono,
            choices: choices.into(),
        }
    }

    pub fn family_for(&self, requested: &str) -> SharedString {
        match requested {
            "Serif" => self.serif.clone(),
            "Sans" | "System" | "" => self.sans.clone(),
            "Monospace" => self.mono.clone(),
            exact => {
                if self.choices.iter().any(|(k, _)| k == exact) {
                    SharedString::from(exact.to_string())
                } else if exact.contains("Serif") || exact.contains("Times") {
                    self.serif.clone()
                } else if exact.contains("Mono") || exact.contains("Code") {
                    self.mono.clone()
                } else {
                    self.sans.clone()
                }
            }
        }
    }
}

/// Geometry of one physical page on the dark workspace.
#[derive(Clone)]
pub struct PageVisual {
    pub page_idx: usize,
    pub sheet_bounds: Bounds<Pixels>,
    pub body_bounds: Bounds<Pixels>,
    pub header_cells: [Bounds<Pixels>; 3],
    pub footer_cells: [Bounds<Pixels>; 3],
}

/// One wrapped line of a table cell: its byte start in the cell text and where it is drawn.
#[derive(Clone)]
pub struct CellLine {
    pub start: usize,
    pub origin: Point<Pixels>,
    pub shaped: Arc<ShapedLine>,
}

/// One cell inside a rendered table row; its text wraps onto as many lines as it needs.
#[derive(Clone)]
pub struct TableCellVisual {
    pub cell_idx: usize,
    pub cell_bounds: Bounds<Pixels>,
    pub text_len: usize,
    pub line_height: Pixels,
    /// Wrapped lines in reading order; always at least one (possibly empty).
    pub lines: Vec<CellLine>,
}

impl TableCellVisual {
    /// The line holding `offset`; a soft-wrap boundary belongs to the line it starts.
    pub fn line_of(&self, offset: usize) -> usize {
        self.lines.iter().rposition(|l| l.start <= offset).unwrap_or(0)
    }

    /// Byte range a caret may take on line `i` (a wrapped line's trailing space is excluded so
    /// its end stays on that line).
    pub fn line_span(&self, i: usize) -> Range<usize> {
        let Some(line) = self.lines.get(i) else {
            return 0..0;
        };
        let end = match self.lines.get(i + 1) {
            Some(_) => line.start + line.shaped.text.trim_end().len(),
            None => self.text_len,
        };
        line.start..end
    }

    pub fn caret_point(&self, offset: usize) -> Point<Pixels> {
        let i = self.line_of(offset);
        self.lines.get(i).map_or(self.cell_bounds.origin, |line| {
            let local = offset.clamp(line.start, self.line_span(i).end) - line.start;
            point(line.origin.x + line.shaped.x_for_index(local), line.origin.y)
        })
    }

    /// The offset nearest `x` on line `i`.
    pub fn offset_on_line(&self, i: usize, x: Pixels) -> usize {
        let span = self.line_span(i);
        self.lines.get(i).map_or(0, |line| {
            let local = line.shaped.closest_index_for_x((x - line.origin.x).max(px(0.)));
            (line.start + local).min(span.end)
        })
    }

    /// The offset nearest `p`, on the line under it.
    pub fn offset_at(&self, p: Point<Pixels>) -> usize {
        let i = self.lines.iter().rposition(|l| l.origin.y <= p.y).unwrap_or(0);
        self.offset_on_line(i, p.x)
    }
}

/// One word + trailing space slice positioned for true inter-word justification.
#[derive(Clone)]
pub struct JustifiedWord {
    pub x_offset: Pixels,
    pub shaped: Arc<ShapedLine>,
}

/// Exact inter-word justification layout for a soft-wrapped paragraph row (`CoreAlign::Justify`).
#[derive(Clone)]
pub struct JustifiedRow {
    pub extra_per_space: Pixels,
    pub space_offsets: Vec<usize>,
    pub words: Vec<JustifiedWord>,
}

impl JustifiedRow {
    pub fn x_for_local(&self, shaped: &ShapedLine, local: usize) -> Pixels {
        let spaces_before = self.space_offsets.iter().filter(|&&sp| sp < local).count();
        shaped.x_for_index(local) + self.extra_per_space * (spaces_before as f32)
    }

    pub fn closest_local_for_rel_x(
        &self,
        shaped: &ShapedLine,
        rel_x: Pixels,
        max_local: usize,
    ) -> usize {
        let mut best_idx = 0usize;
        let mut best_err = f32::MAX;
        let text = shaped.text.as_ref();
        let limit = max_local.min(text.len());
        for (idx, _) in text
            .char_indices()
            .take_while(|(i, _)| *i <= limit)
            .chain(std::iter::once((limit, '\0')))
        {
            let err = (self.x_for_local(shaped, idx) - rel_x).abs().as_f32();
            if err < best_err {
                best_err = err;
                best_idx = idx;
            }
        }
        best_idx
    }
}

/// Visual payload for a single row in the flat document line index.
#[derive(Clone)]
pub enum VisualRowKind {
    Text {
        text_origin: Point<Pixels>,
        text_width: Pixels,
        align: CoreAlign,
        text_start: usize,
        text_len: usize,
        has_trailing_wrap_space: bool,
        shaped: Arc<ShapedLine>,
        justified: Option<JustifiedRow>,
        marker: Option<(Point<Pixels>, Arc<ShapedLine>)>,
        code_gutter_num: Option<(Point<Pixels>, Arc<ShapedLine>)>,
    },
    TableRow {
        cols: Vec<TableCellVisual>,
        is_header: bool,
    },
    Image {
        image_bounds: Bounds<Pixels>,
        visual: ImageVisualKind,
        /// Decoded-on-demand source for an imported image (`ImageVisualKind::External`); `None`
        /// for the built-in vector figures.
        source: Option<Arc<parallax::gpui::Image>>,
        caption: Option<(Point<Pixels>, Arc<ShapedLine>)>,
    },
    Divider {
        y_mid: Pixels,
        x_start: Pixels,
        width: Pixels,
    },
}

/// One visual row in reading order across the entire multi-page document.
#[derive(Clone)]
pub struct VisualRow {
    pub block_idx: usize,
    pub page_idx: usize,
    pub row_bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    pub doc_start: DocPos,
    pub doc_end: DocPos,
    pub is_soft_wrapped: bool,
    pub kind: VisualRowKind,
}

/// Background/border decoration painted behind a contiguous slice of rows on one page.
#[derive(Clone)]
pub struct BlockSliceDecoration {
    pub bounds: Bounds<Pixels>,
    pub background_rgb: Option<u32>,
    pub left_accent: Option<(u32, f32)>,
    pub border: Option<(u32, f32)>,
}

/// Complete cached multi-page layout used for painting, hit-testing, and keyboard navigation.
#[derive(Clone, Default)]
pub struct DocumentLayout {
    pub bounds: Bounds<Pixels>,
    /// The desk the docked panels cover, left and right, when this was laid out.
    pub insets: (Pixels, Pixels),
    pub scale: f32,
    pub pages: Vec<PageVisual>,
    pub rows: Vec<VisualRow>,
    pub decorations: Vec<BlockSliceDecoration>,
}

impl DocumentLayout {
    /// The same layout moved by `delta`: scrolling only moves the canvas, so the shaped rows are
    /// reused instead of re-laying-out the whole document every scroll frame.
    pub fn translated(&self, delta: Point<Pixels>) -> Self {
        let at = |p: Point<Pixels>| p + delta;
        let rect = |b: Bounds<Pixels>| Bounds::new(b.origin + delta, b.size);
        let line = |l: &Option<(Point<Pixels>, Arc<ShapedLine>)>| l.as_ref().map(|(p, s)| (at(*p), s.clone()));
        let rows = self.rows.iter().map(|row| {
            let kind = match &row.kind {
                VisualRowKind::Text { text_origin, text_width, align, text_start, text_len, has_trailing_wrap_space, shaped, justified, marker, code_gutter_num } => VisualRowKind::Text {
                    text_origin: at(*text_origin),
                    text_width: *text_width,
                    align: *align,
                    text_start: *text_start,
                    text_len: *text_len,
                    has_trailing_wrap_space: *has_trailing_wrap_space,
                    shaped: shaped.clone(),
                    justified: justified.clone(),
                    marker: line(marker),
                    code_gutter_num: line(code_gutter_num),
                },
                VisualRowKind::TableRow { cols, is_header } => VisualRowKind::TableRow {
                    cols: cols.iter().map(|c| TableCellVisual {
                        cell_bounds: rect(c.cell_bounds),
                        lines: c.lines.iter().map(|l| CellLine { origin: at(l.origin), ..l.clone() }).collect(),
                        ..c.clone()
                    }).collect(),
                    is_header: *is_header,
                },
                VisualRowKind::Image { image_bounds, visual, source, caption } => VisualRowKind::Image {
                    image_bounds: rect(*image_bounds),
                    visual: *visual,
                    source: source.clone(),
                    caption: line(caption),
                },
                VisualRowKind::Divider { y_mid, x_start, width } => VisualRowKind::Divider {
                    y_mid: *y_mid + delta.y,
                    x_start: *x_start + delta.x,
                    width: *width,
                },
            };
            VisualRow { row_bounds: rect(row.row_bounds), kind, ..row.clone() }
        }).collect();
        Self {
            bounds: rect(self.bounds),
            insets: self.insets,
            scale: self.scale,
            pages: self.pages.iter().map(|p| PageVisual {
                page_idx: p.page_idx,
                sheet_bounds: rect(p.sheet_bounds),
                body_bounds: rect(p.body_bounds),
                header_cells: p.header_cells.map(rect),
                footer_cells: p.footer_cells.map(rect),
            }).collect(),
            rows,
            decorations: self.decorations.iter().map(|d| BlockSliceDecoration { bounds: rect(d.bounds), ..d.clone() }).collect(),
        }
    }

    pub fn page_count(&self) -> usize {
        self.pages.len().max(1)
    }

    /// Remaining vertical points on the page containing `pos` (used for predictable image fit checks).
    pub fn remaining_page_space_pt(&self, pos: DocPos, doc: &Document) -> everyword_core::SpaceBudget {
        let scale = self.scale.max(0.25);
        let available_width_pt = doc.page_setup.content_width_pt();
        let (row_idx, _, _) = self.locate_caret(pos);
        let Some(row) = self.rows.get(row_idx) else {
            return everyword_core::SpaceBudget {
                available_width_pt,
                remaining_height_pt: doc.page_setup.content_height_pt(),
            };
        };
        let Some(page) = self.pages.get(row.page_idx) else {
            return everyword_core::SpaceBudget {
                available_width_pt,
                remaining_height_pt: doc.page_setup.content_height_pt(),
            };
        };
        let bottom = page.body_bounds.origin.y + page.body_bounds.size.height;
        let used_bottom = row.row_bounds.origin.y + row.row_bounds.size.height;
        // Report the space there is: an invented minimum would let the fit check say
        // "Fits" for a figure the page cannot hold (the staging sheet's whole promise).
        let rem_px = (bottom - used_bottom).max(px(0.));
        everyword_core::SpaceBudget {
            available_width_pt,
            remaining_height_pt: (rem_px.as_f32() / scale).max(0.0),
        }
    }

    /// Checks whether `pt` hits a 3-column header or footer cell on any page.
    pub fn band_slot_for_point(&self, pt: Point<Pixels>) -> Option<(usize, BandSlot)> {
        let header_slots = [
            BandSlot::HeaderLeft,
            BandSlot::HeaderCenter,
            BandSlot::HeaderRight,
        ];
        let footer_slots = [
            BandSlot::FooterLeft,
            BandSlot::FooterCenter,
            BandSlot::FooterRight,
        ];
        for page in &self.pages {
            for (col, slot) in header_slots.into_iter().enumerate() {
                if page.header_cells[col].contains(&pt) {
                    return Some((page.page_idx, slot));
                }
            }
            for (col, slot) in footer_slots.into_iter().enumerate() {
                if page.footer_cells[col].contains(&pt) {
                    return Some((page.page_idx, slot));
                }
            }
        }
        None
    }

    /// Maps ANY window-space point onto the nearest [`VisualRow`] and exact character [`DocPos`].
    pub fn pos_for_point(&self, pt: Point<Pixels>) -> DocPos {
        if self.rows.is_empty() {
            return DocPos::default();
        }

        // Pick the visual row with minimum vertical distance to `pt.y`.
        let mut best_idx = 0usize;
        let mut best_dist = f32::MAX;
        for (idx, row) in self.rows.iter().enumerate() {
            let top = row.row_bounds.origin.y.as_f32();
            let bot = top + row.row_bounds.size.height.as_f32();
            let py = pt.y.as_f32();
            let dist = if py < top {
                top - py
            } else if py > bot {
                py - bot
            } else {
                0.0
            };
            if dist < best_dist {
                best_dist = dist;
                best_idx = idx;
                if dist == 0.0 {
                    break;
                }
            }
        }

        // Clicking well below the final row snaps cleanly to the end of the document.
        if best_idx + 1 == self.rows.len() {
            let last = &self.rows[best_idx];
            let bot = last.row_bounds.origin.y + last.row_bounds.size.height;
            if pt.y > bot + last.line_height * 0.5 && !matches!(last.kind, VisualRowKind::TableRow { .. })
            {
                return last.doc_end;
            }
        }

        Self::pos_in_row_at(&self.rows[best_idx], pt)
    }

    fn pos_in_row_at(row: &VisualRow, pt: Point<Pixels>) -> DocPos {
        let x = pt.x;
        match &row.kind {
            VisualRowKind::Text {
                text_origin,
                text_width,
                align,
                text_start,
                text_len,
                has_trailing_wrap_space,
                shaped,
                justified,
                ..
            } => {
                let max_local = if row.is_soft_wrapped && *has_trailing_wrap_space {
                    text_len.saturating_sub(1)
                } else {
                    *text_len
                };
                let local = if let Some(j) = justified {
                    let rel_x = (x - text_origin.x).max(px(0.));
                    j.closest_local_for_rel_x(shaped, rel_x, max_local)
                } else {
                    let draw_x = aligned_x(text_origin.x, *text_width, shaped.width, *align);
                    let rel_x = (x - draw_x).max(px(0.));
                    shaped.closest_index_for_x(rel_x).min(max_local)
                };
                DocPos::at(row.block_idx, text_start + local)
            }
            VisualRowKind::TableRow { cols, .. } => {
                let Some(first) = cols.first() else {
                    return row.doc_start;
                };
                let cell = cols
                    .iter()
                    .find(|c| x <= c.cell_bounds.origin.x + c.cell_bounds.size.width)
                    .unwrap_or_else(|| cols.last().unwrap_or(first));
                DocPos::cell(row.block_idx, cell.cell_idx, cell.offset_at(pt))
            }
            VisualRowKind::Image { image_bounds, .. } => {
                let mid = image_bounds.origin.x + image_bounds.size.width * 0.5;
                if x < mid { row.doc_start } else { row.doc_end }
            }
            VisualRowKind::Divider { .. } => row.doc_start,
        }
    }

    /// Locates `(row_index, caret_top_left, line_height)` for `pos`.
    pub fn locate_caret(&self, pos: DocPos) -> (usize, Point<Pixels>, Pixels) {
        if self.rows.is_empty() {
            return (0, self.bounds.origin, px(18.));
        }

        let mut chosen_idx = self.rows.len() - 1;
        for (idx, row) in self.rows.iter().enumerate() {
            if row.block_idx < pos.block_idx {
                continue;
            }
            if row.block_idx > pos.block_idx {
                chosen_idx = idx.saturating_sub(1);
                break;
            }
            match &row.kind {
                VisualRowKind::TableRow { cols, .. } => {
                    if cols.iter().any(|c| c.cell_idx == pos.cell_idx) {
                        chosen_idx = idx;
                        break;
                    }
                    if cols.last().is_some_and(|c| pos.cell_idx > c.cell_idx) {
                        continue;
                    }
                    chosen_idx = idx;
                    break;
                }
                _ => {
                    let in_row = if row.is_soft_wrapped {
                        pos.offset < row.doc_end.offset
                    } else {
                        pos.offset <= row.doc_end.offset
                    };
                    if in_row {
                        chosen_idx = idx;
                        break;
                    }
                }
            }
        }

        let row = &self.rows[chosen_idx];
        match &row.kind {
            VisualRowKind::Text {
                text_origin,
                text_width,
                align,
                text_start,
                text_len,
                shaped,
                justified,
                ..
            } => {
                let local = pos.offset.saturating_sub(*text_start).min(*text_len);
                let caret_x = if let Some(j) = justified {
                    text_origin.x + j.x_for_local(shaped, local)
                } else {
                    let draw_x = aligned_x(text_origin.x, *text_width, shaped.width, *align);
                    draw_x + shaped.x_for_index(local)
                };
                (chosen_idx, point(caret_x, text_origin.y), row.line_height)
            }
            VisualRowKind::TableRow { cols, .. } => {
                if let Some(cell) = cols
                    .iter()
                    .find(|c| c.cell_idx == pos.cell_idx)
                    .or_else(|| cols.first())
                {
                    (chosen_idx, cell.caret_point(pos.offset), cell.line_height)
                } else {
                    (chosen_idx, row.row_bounds.origin, row.line_height)
                }
            }
            VisualRowKind::Image { image_bounds, .. } => {
                let x = if pos.offset == 0 {
                    image_bounds.origin.x
                } else {
                    image_bounds.origin.x + image_bounds.size.width
                };
                (
                    chosen_idx,
                    point(x, image_bounds.origin.y),
                    image_bounds.size.height.min(px(28.)),
                )
            }
            VisualRowKind::Divider { x_start, y_mid, .. } => (
                chosen_idx,
                point(*x_start, *y_mid - px(8.)),
                px(16.),
            ),
        }
    }

    pub fn caret_bounds(&self, pos: DocPos) -> Bounds<Pixels> {
        let (_, origin, lh) = self.locate_caret(pos);
        Bounds::new(origin, size(px(2.), lh))
    }

    /// Moves one visual line up (`dir = -1`) or down (`dir = +1`), preserving horizontal `preferred_x`
    /// across wrapped lines, paragraphs, lists, code blocks, tables, and page breaks.
    pub fn move_vertical(
        &self,
        current: DocPos,
        dir: i32,
        preferred_x: Option<Pixels>,
    ) -> (DocPos, Pixels) {
        if self.rows.is_empty() {
            return (current, px(0.));
        }
        let (row_idx, caret_pt, _) = self.locate_caret(current);
        let target_x = preferred_x.unwrap_or(caret_pt.x);

        // Inside a wrapped table cell, Up/Down first move between the cell's own lines.
        if let VisualRowKind::TableRow { cols, .. } = &self.rows[row_idx].kind
            && let Some(cell) = cols.iter().find(|c| c.cell_idx == current.cell_idx)
            && let Some(line) = cell.line_of(current.offset).checked_add_signed(dir as isize)
            && line < cell.lines.len()
        {
            let offset = cell.offset_on_line(line, target_x);
            return (DocPos::cell(current.block_idx, cell.cell_idx, offset), target_x);
        }

        let next_idx = if dir < 0 {
            if row_idx == 0 {
                return (self.rows[0].doc_start, target_x);
            }
            row_idx - 1
        } else {
            if row_idx + 1 >= self.rows.len() {
                return (self.rows[row_idx].doc_end, target_x);
            }
            row_idx + 1
        };

        // Enter the next row on its nearest line: its top going down, its bottom going up.
        let bounds = self.rows[next_idx].row_bounds;
        let y = if dir < 0 { bounds.bottom() - px(1.) } else { bounds.top() };
        let next_pos = Self::pos_in_row_at(&self.rows[next_idx], point(target_x, y));
        (next_pos, target_x)
    }

    /// Start and end [`DocPos`] of the visual wrapped line (or table cell) containing `pos`.
    pub fn visual_line_endpoints(&self, pos: DocPos) -> (DocPos, DocPos) {
        if self.rows.is_empty() {
            return (pos, pos);
        }
        let (row_idx, _, _) = self.locate_caret(pos);
        let row = &self.rows[row_idx];
        match &row.kind {
            VisualRowKind::Text {
                text_start,
                text_len,
                has_trailing_wrap_space,
                ..
            } => {
                let end_local = if row.is_soft_wrapped && *has_trailing_wrap_space {
                    text_len.saturating_sub(1)
                } else {
                    *text_len
                };
                (
                    DocPos::at(row.block_idx, *text_start),
                    DocPos::at(row.block_idx, *text_start + end_local),
                )
            }
            VisualRowKind::TableRow { cols, .. } => {
                if let Some(cell) = cols.iter().find(|c| c.cell_idx == pos.cell_idx) {
                    let span = cell.line_span(cell.line_of(pos.offset));
                    (
                        DocPos::cell(row.block_idx, cell.cell_idx, span.start),
                        DocPos::cell(row.block_idx, cell.cell_idx, span.end),
                    )
                } else {
                    (row.doc_start, row.doc_end)
                }
            }
            _ => (row.doc_start, row.doc_end),
        }
    }
}

/// Multi-page GPUI `Element` rendering all pages, 3-column headers/footers, and body content.
#[derive(Clone)]
pub struct DocumentCanvas {
    pub shell: Entity<EditorShell>,
    pub focus_handle: FocusHandle,
    pub document: Rc<Document>,
    pub cached_layout: Option<Rc<DocumentLayout>>,
    pub fonts: FontCatalog,
    /// Paper px per point: 1.0 at 100% zoom.
    pub scale: f32,
    /// The desk the docked navigator (left) and inspector (right) cover; pages centre in the rest.
    pub insets: (Pixels, Pixels),
    pub hidden_flight_block: Option<usize>,
    pub edit_target: EditTarget,
    pub band_caret: usize,
    pub hovered_band: Option<(usize, BandSlot)>,
    pub show_caret: bool,
    pub sel_start: DocPos,
    pub sel_end: DocPos,
    pub selection_color: Hsla,
    pub caret_color: Hsla,
    /// Find & Replace matches in reading order, and the selected one.
    pub find_matches: (Rc<[everyword_core::FindMatch]>, Option<usize>),
    /// Writing diagnostics: red spelling squiggles, blue grammar squiggles.
    pub diagnostics: Rc<[everyword_core::TextDiagnostic]>,
    /// The range currently being read aloud (karaoke highlight), when speaking.
    pub speaking_range: Option<(DocPos, DocPos)>,
}

/// A retained GPUI paint boundary for the paper, independent of the surrounding controls.
pub(crate) struct PaperView(pub DocumentCanvas);

impl parallax::gpui::Render for PaperView {
    fn render(&mut self, _: &mut Window, _: &mut parallax::gpui::Context<Self>) -> impl parallax::gpui::IntoElement {
        self.0.clone()
    }
}

impl DocumentCanvas {
    pub(crate) fn same_paint_inputs(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.document, &other.document)
            && self.scale == other.scale
            && self.insets == other.insets
            && self.hidden_flight_block == other.hidden_flight_block
            && self.edit_target == other.edit_target
            && self.band_caret == other.band_caret
            && self.hovered_band == other.hovered_band
            && self.show_caret == other.show_caret
            && self.sel_start == other.sel_start && self.sel_end == other.sel_end
            && self.selection_color == other.selection_color && self.caret_color == other.caret_color
            && Rc::ptr_eq(&self.find_matches.0, &other.find_matches.0)
            && self.find_matches.1 == other.find_matches.1
            && Rc::ptr_eq(&self.diagnostics, &other.diagnostics)
            && self.speaking_range == other.speaking_range
    }
}

type ShapedBandPair = ([Arc<ShapedLine>; 3], [Arc<ShapedLine>; 3]);

pub struct CanvasPrepaint {
    layout: Rc<DocumentLayout>,
    band_lines: Vec<ShapedBandPair>,
    /// One per page: text is edited on paper, so the I-beam shows there and the desk keeps the arrow.
    sheets: Vec<Hitbox>,
}

impl Element for DocumentCanvas {
    type RequestLayoutState = ();
    type PrepaintState = CanvasPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::from("everyword-doc-canvas")))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let doc = self.document.clone();
        let fonts = self.fonts.clone();
        let (scale, insets) = (self.scale, self.insets);
        let cached = self.cached_layout.clone();

        let mut layout_style = Style::default();
        layout_style.size.width = parallax::gpui::relative(1.).into();

        let layout_id = window.request_measured_layout(
            layout_style,
            move |known_dimensions, available_space, window, _cx| {
                let avail_w = known_dimensions
                    .width
                    .or(match available_space.width {
                        parallax::gpui::AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(px(820.));
                let page_w = px(doc.page_setup.width_pt * scale);
                let width = avail_w.max(insets.0 + page_w + px(Grid::PAGE_GUTTER * 2.) + insets.1);
                // Pagination uses physical page margins. Only page centering depends on viewport width.
                let measured;
                let layout = match cached.as_deref() {
                    Some(layout) => layout,
                    None => {
                        measured = build_document_layout(
                            &doc, &fonts, scale, insets,
                            Bounds::new(point(px(0.), px(0.)), size(width, px(900.))), window,
                        );
                        &measured
                    }
                };
                let total_h = layout.pages.last()
                    .map(|p| p.sheet_bounds.bottom() - layout.bounds.top() + px(Grid::CANVAS_BOTTOM_PAD))
                    .unwrap_or(px(900.));
                Size {
                    width,
                    height: total_h,
                }
            },
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (scale, insets) = (self.scale, self.insets);
        // Scrolling moves the canvas and the panels move the page: both only translate the layout.
        let layout = match self.cached_layout.as_ref() {
            Some(cached) if cached.bounds == bounds && cached.insets == insets => cached.clone(),
            Some(cached) if cached.bounds.size == bounds.size && cached.scale == scale => {
                let page_w = px(self.document.page_setup.width_pt * scale);
                let shift = page_left(bounds, insets, page_w) - page_left(cached.bounds, cached.insets, page_w);
                let mut moved = cached.translated(point(shift, bounds.origin.y - cached.bounds.origin.y));
                moved.bounds = bounds;
                moved.insets = insets;
                Rc::new(moved)
            }
            _ => Rc::new(build_document_layout(&self.document, &self.fonts, scale, insets, bounds, window)),
        };
        // Ask the canvas scroll view to reveal a moved caret, padded to stay clear of the floating
        // toolbar above and the bottom bar below (the scroll applies from the next frame).
        let reveal = self.shell.update(cx, |shell, _| {
            let pending = shell.caret_reveal == CaretReveal::Pending;
            shell.caret_reveal = CaretReveal::Idle;
            // Header/footer cells are only edited after clicking them, so they are already visible.
            (pending && shell.edit_target == EditTarget::Body).then(|| layout.caret_bounds(shell.sel_head))
        });
        if let Some(caret) = reveal {
            // Clear of the docked bar above and the page counter below.
            let above = px(Grid::CANVAS_TOP_PAD);
            let below = px(Grid::CANVAS_BOTTOM_PAD);
            window.request_autoscroll(Bounds::from_corners(
                point(caret.left(), caret.top() - above),
                point(caret.right(), caret.bottom() + below),
            ));
        }
        let total_pages = layout.page_count();
        let band_lines = shape_all_band_lines(
            &self.document.header_footer,
            &self.document.title,
            &self.fonts,
            scale,
            total_pages,
            self.edit_target,
            window,
        );

        let cached = layout.clone();
        self.shell.update(cx, |shell, _| {
            shell.doc_layout = cached;
            shell.layout_source = Some((self.document.clone(), window.scale_factor()));
        });

        let sheets = layout.pages.iter().map(|p| window.insert_hitbox(p.sheet_bounds, HitboxBehavior::Normal)).collect();
        CanvasPrepaint { layout, band_lines, sheets }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for sheet in &prepaint.sheets {
            window.set_cursor_style(CursorStyle::IBeam, sheet);
        }
        window.handle_input(
            &self.focus_handle,
            ElementInputHandler::new(bounds, self.shell.clone()),
            cx,
        );

        let scale = prepaint.layout.scale;
        let band_lh = px((16.0 * scale).max(12.0));
        let paper_bg: Hsla = rgb(ChromeColors::PAPER).into();
        let violet: Hsla = rgb(ChromeColors::VIOLET).into();
        let shadows: Vec<_> = SHEET_SHADOWS.iter().map(|s| s.shadow()).collect();
        let sheet_corners = Corners::all(px(Grid::PAPER_RADIUS));
        let viewport = window.content_mask().bounds;

        // 1. Paint archival warm paper sheets with short contact shadows
        for (page, (hdr_shaped, ftr_shaped)) in
            prepaint.layout.pages.iter().zip(&prepaint.band_lines)
        {
            if !viewport.intersects(&page.sheet_bounds.dilate(px(6.))) {
                continue;
            }
            window.paint_drop_shadows(page.sheet_bounds, sheet_corners, CornerShape::Circular, &shadows);
            // The sheet's top edge-light: separates paper from desk where the shadow falls on black.
            window.paint_quad(fill(
                Bounds::new(page.sheet_bounds.origin, size(page.sheet_bounds.size.width, px(1.))),
                hsla(0., 0., 1., SHEET_EDGE_ALPHA),
            ));
            window.paint_quad(
                quad(
                    page.sheet_bounds,
                    sheet_corners,
                    paper_bg,
                    Edges::all(px(0.)),
                    transparent_black(),
                    BorderStyle::Solid,
                )
                .corner_shape(CornerShape::Continuous),
            );

            paint_band_cells(
                &page.header_cells,
                hdr_shaped,
                [
                    BandSlot::HeaderLeft,
                    BandSlot::HeaderCenter,
                    BandSlot::HeaderRight,
                ],
                page.page_idx,
                band_lh,
                self.edit_target,
                self.hovered_band,
                self.band_caret,
                self.show_caret,
                violet,
                window,
                cx,
            );
            paint_band_cells(
                &page.footer_cells,
                ftr_shaped,
                [
                    BandSlot::FooterLeft,
                    BandSlot::FooterCenter,
                    BandSlot::FooterRight,
                ],
                page.page_idx,
                band_lh,
                self.edit_target,
                self.hovered_band,
                self.band_caret,
                self.show_caret,
                violet,
                window,
                cx,
            );
        }

        // 2. Paint clean tagless block decorations (continuous corners, zero badge clutter)
        for deco in &prepaint.layout.decorations {
            if !viewport.intersects(&deco.bounds) {
                continue;
            }
            if let Some(bg_hex) = deco.background_rgb {
                window.paint_quad(
                    quad(
                        deco.bounds,
                        Corners::all(px(6.)),
                        rgb(bg_hex),
                        Edges::all(px(0.)),
                        transparent_black(),
                        BorderStyle::Solid,
                    )
                    .corner_shape(CornerShape::Continuous),
                );
            }
            if let Some((b_hex, b_pt)) = deco.border
                && b_pt > 0.0
            {
                window.paint_quad(
                    quad(
                        deco.bounds,
                        Corners::all(px(6.)),
                        transparent_black(),
                        Edges::all(px(b_pt * scale)),
                        rgb(b_hex),
                        BorderStyle::Solid,
                    )
                    .corner_shape(CornerShape::Continuous),
                );
            }
            if let Some((a_hex, a_pt)) = deco.left_accent
                && a_pt > 0.0
            {
                let bar = Bounds::new(
                    deco.bounds.origin,
                    size(px(a_pt * scale), deco.bounds.size.height),
                );
                window.paint_quad(
                    quad(
                        bar,
                        Corners::all(px(1.5)),
                        rgb(a_hex),
                        Edges::all(px(0.)),
                        transparent_black(),
                        BorderStyle::Solid,
                    )
                    .corner_shape(CornerShape::Continuous),
                );
            }
        }

        // 3. Paint continuous selection highlights, justified/aligned text runs, tables, images, dividers
        let has_selection = self.edit_target == EditTarget::Body && self.sel_start < self.sel_end;
        for row in &prepaint.layout.rows {
            if !viewport.intersects(&row.row_bounds.dilate(row.line_height)) {
                continue;
            }
            // Find matches overlapping this row (matches are in reading order).
            let (matches, current) = &self.find_matches;
            let first = matches.partition_point(|m| m.end.block_idx < row.block_idx);
            for (i, m) in matches.iter().enumerate().skip(first).take_while(|(_, m)| m.start.block_idx <= row.block_idx) {
                let strength = if Some(i) == *current { 0.8 } else { 0.35 };
                paint_row_selection(row, m.start, m.end, rgb(ChromeColors::AMBER).opacity(strength).into(), window);
            }
            if has_selection {
                paint_row_selection(
                    row,
                    self.sel_start,
                    self.sel_end,
                    self.selection_color,
                    window,
                );
            }
            // Writing diagnostics: a wavy squiggle under each flagged range on this row.
            for diagnostic in self.diagnostics.iter().filter(|d| d.start.block_idx == row.block_idx) {
                let color: Hsla = rgb(if crate::language::squiggle_is_spelling(diagnostic.kind) {
                    ChromeColors::PAPER_SPELL
                } else {
                    ChromeColors::PAPER_GRAMMAR
                })
                .into();
                paint_row_squiggle(row, diagnostic.start, diagnostic.end, color, window);
            }
            // Read-aloud karaoke: the range the OS voice is currently speaking.
            if let Some((start, end)) = self.speaking_range {
                paint_row_selection(row, start, end, violet.opacity(0.22), window);
            }

            match &row.kind {
                VisualRowKind::Text {
                    text_origin,
                    text_width,
                    align,
                    shaped,
                    justified,
                    marker,
                    code_gutter_num,
                    ..
                } => {
                    if let Some((m_pt, m_line)) = marker {
                        let _ = m_line.paint(
                            *m_pt,
                            row.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                    if let Some((g_pt, g_line)) = code_gutter_num {
                        let _ = g_line.paint(
                            *g_pt,
                            row.line_height,
                            TextAlign::Right,
                            Some(px(22.0 * scale)),
                            window,
                            cx,
                        );
                    }
                    if let Some(j) = justified {
                        for word in &j.words {
                            let pt = point(text_origin.x + word.x_offset, text_origin.y);
                            let _ = word.shaped.paint_background(
                                pt,
                                row.line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            let _ = word.shaped.paint(
                                pt,
                                row.line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    } else {
                        let gpui_align = map_align(*align);
                        let align_w = Some(*text_width);
                        let _ = shaped.paint_background(
                            *text_origin,
                            row.line_height,
                            gpui_align,
                            align_w,
                            window,
                            cx,
                        );
                        let _ = shaped.paint(
                            *text_origin,
                            row.line_height,
                            gpui_align,
                            align_w,
                            window,
                            cx,
                        );
                    }
                }
                VisualRowKind::TableRow { cols, is_header } => {
                    let grid_color: Hsla = rgb(ChromeColors::PAPER_RULE).into();
                    let hdr_bg: Hsla = rgb(ChromeColors::PAPER_WELL).into();
                    for cell in cols {
                        let is_active_cell = self.edit_target == EditTarget::Body
                            && self.sel_end.block_idx == row.block_idx
                            && self.sel_end.cell_idx == cell.cell_idx;
                        let fill_color: Hsla = if *is_header {
                            hdr_bg
                        } else {
                            transparent_black()
                        };
                        window.paint_quad(quad(
                            cell.cell_bounds,
                            Corners::default(),
                            fill_color,
                            Edges::all(px(1.)),
                            if is_active_cell {
                                violet
                            } else {
                                grid_color
                            },
                            BorderStyle::Solid,
                        ));
                        for line in &cell.lines {
                            let _ = line.shaped.paint(
                                line.origin,
                                cell.line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                }
                VisualRowKind::Image {
                    image_bounds,
                    visual,
                    source,
                    caption,
                } => {
                    // Law #20: while a staged figure is mid-arc flight onto this block, hide the landing
                    // placeholder so the single shared-ID figure shuttle lands without double-painting.
                    if self.hidden_flight_block != Some(row.block_idx) {
                        let crop = self
                            .document
                            .blocks
                            .get(row.block_idx)
                            .and_then(|b| match &b.kind {
                                BlockKind::Image(img) => Some(img.crop.clamped()),
                                _ => None,
                            })
                            .unwrap_or_default();
                        // An imported image paints its real pixels clipped to the crop window:
                        // `bounds` is the visible rect, `image_bounds` the whole frame under it.
                        let painted = source
                            .clone()
                            .and_then(|source| source.use_render_image(window, cx))
                            .is_some_and(|data| {
                                let full_w = image_bounds.size.width / crop.width.max(f32::EPSILON);
                                let full_h = image_bounds.size.height / crop.height.max(f32::EPSILON);
                                let full = Bounds::new(
                                    point(
                                        image_bounds.origin.x - full_w * crop.left,
                                        image_bounds.origin.y - full_h * crop.top,
                                    ),
                                    size(full_w, full_h),
                                );
                                window
                                    .paint_image(*image_bounds, full, Corners::all(px(4.)), data, 0, false)
                                    .is_ok()
                            });
                        if !painted {
                            paint_vector_figure(*image_bounds, *visual, window);
                        }
                    }
                    if let Some((c_pt, c_line)) = caption {
                        let _ = c_line.paint(
                            *c_pt,
                            px(15.0 * scale),
                            TextAlign::Center,
                            Some(image_bounds.size.width),
                            window,
                            cx,
                        );
                    }
                }
                VisualRowKind::Divider {
                    y_mid,
                    x_start,
                    width,
                } => {
                    window.paint_quad(fill(
                        Bounds::new(point(*x_start, *y_mid), size(*width, px(1.))),
                        rgb(ChromeColors::PAPER_RULE),
                    ));
                }
            }
        }

        // 4. Paint crisp 2px violet caret in the document body
        if self.edit_target == EditTarget::Body && self.show_caret && self.sel_start == self.sel_end
        {
            let caret_bounds = prepaint.layout.caret_bounds(self.sel_end);
            window.paint_quad(fill(caret_bounds, self.caret_color));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_band_cells(
    cells: &[Bounds<Pixels>; 3],
    shaped: &[Arc<ShapedLine>; 3],
    slots: [BandSlot; 3],
    page_idx: usize,
    lh: Pixels,
    edit_target: EditTarget,
    hovered_band: Option<(usize, BandSlot)>,
    band_caret: usize,
    show_caret: bool,
    violet: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let aligns = [TextAlign::Left, TextAlign::Center, TextAlign::Right];
    let band_hovered = hovered_band.is_some_and(|(p, s)| p == page_idx && slots.contains(&s));
    let band_active = matches!(
        edit_target,
        EditTarget::Band {
            page_idx: p,
            slot: s
        } if p == page_idx && slots.contains(&s)
    );

    for i in 0..3 {
        let cell = cells[i];
        let is_this_active = edit_target
            == EditTarget::Band {
                page_idx,
                slot: slots[i],
            };

        // Show the 3-column blocked outlines when hovering or editing headers/footers!
        if band_hovered || band_active {
            window.paint_quad(quad(
                cell,
                Corners::all(px(3.)),
                if is_this_active {
                    violet.opacity(0.06)
                } else {
                    transparent_black()
                },
                Edges::all(px(1.)),
                if is_this_active {
                    violet
                } else {
                    rgb(ChromeColors::PAPER_RULE).into()
                },
                BorderStyle::Solid,
            ));
        }

        let inner_x = cell.origin.x + px(4.);
        let inner_w = (cell.size.width - px(8.)).max(px(10.));
        let inner_y = cell.origin.y + (cell.size.height - lh) * 0.5;
        // A long header/footer string clips at its own cell instead of spilling over the
        // neighbouring column (visible at phone widths, where columns are ~80px).
        let _ = window.with_content_mask(Some(ContentMask { bounds: cell }), |window| {
            shaped[i].paint(point(inner_x, inner_y), lh, aligns[i], Some(inner_w), window, cx)
        });

        if is_this_active && show_caret {
            let clamped = band_caret.min(shaped[i].len());
            let base_x = match aligns[i] {
                TextAlign::Left => inner_x,
                TextAlign::Center => inner_x + (inner_w - shaped[i].width) * 0.5,
                TextAlign::Right => inner_x + (inner_w - shaped[i].width),
            };
            let cx_pos = base_x + shaped[i].x_for_index(clamped);
            window.paint_quad(fill(
                Bounds::new(point(cx_pos, inner_y), size(px(1.8), lh)),
                violet,
            ));
        }
    }
}

fn shape_all_band_lines(
    hf: &HeaderFooter,
    title: &str,
    fonts: &FontCatalog,
    scale: f32,
    total_pages: usize,
    edit_target: EditTarget,
    window: &mut Window,
) -> Vec<ShapedBandPair> {
    // `.band`: 12.5px sans in the second paper ink.
    let font_size = px((12.5 * scale).max(9.0 * scale));
    let mut out = Vec::with_capacity(total_pages);

    for p in 0..total_pages {
        let page_num = p + 1;
        let hdr_editing = matches!(
            edit_target,
            EditTarget::Band {
                page_idx,
                slot: BandSlot::HeaderLeft | BandSlot::HeaderCenter | BandSlot::HeaderRight
            } if page_idx == p
        );
        let ftr_editing = matches!(
            edit_target,
            EditTarget::Band {
                page_idx,
                slot: BandSlot::FooterLeft | BandSlot::FooterCenter | BandSlot::FooterRight
            } if page_idx == p
        );

        let hdr_texts = if hdr_editing {
            [
                hf.header.left.clone(),
                hf.header.center.clone(),
                hf.header.right.clone(),
            ]
        } else {
            hf.header.resolved_cells(page_num, total_pages, title)
        };
        let ftr_texts = if ftr_editing {
            [
                hf.footer.left.clone(),
                hf.footer.center.clone(),
                hf.footer.right.clone(),
            ]
        } else {
            hf.footer.resolved_cells(page_num, total_pages, title)
        };

        let shape_cell = |text: String| -> Arc<ShapedLine> {
            let runs = if text.is_empty() {
                Vec::new()
            } else {
                vec![TextRun {
                    len: text.len(),
                    font: Font {
                        family: fonts.sans.clone(),
                        weight: GpuiFontWeight::NORMAL,
                        style: FontStyle::Normal,
                        ..Default::default()
                    },
                    color: rgb(ChromeColors::PAPER_INK2).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            };
            Arc::new(window.text_system().shape_line(
                SharedString::from(text),
                font_size,
                &runs,
                None,
            ))
        };

        out.push((hdr_texts.map(shape_cell), ftr_texts.map(shape_cell)));
    }
    out
}

/// One visual line from [`shape_wrapped`]: its byte range in the text and its shaped slice.
type WrappedLine = (Range<usize>, Arc<ShapedLine>);

/// Shapes `text` once and splits it at GPUI's soft-wrap boundaries for `wrap_width`: each visual
/// line's byte range and its shaped slice (one empty line for empty text).
fn shape_wrapped(
    text: &str,
    font_size: Pixels,
    runs: &[TextRun],
    wrap_width: Pixels,
    window: &mut Window,
) -> Vec<WrappedLine> {
    let shared = SharedString::from(text.to_string());
    let mut ends: Vec<usize> = if text.is_empty() {
        Vec::new()
    } else {
        window
            .text_system()
            .shape_text(shared.clone(), font_size, runs, Some(wrap_width), None)
            .ok()
            .and_then(|mut v| v.pop())
            .map(|wl| {
                wl.wrap_boundaries
                    .iter()
                    .filter_map(|wb| {
                        wl.unwrapped_layout
                            .runs
                            .get(wb.run_ix)
                            .and_then(|r| r.glyphs.get(wb.glyph_ix))
                            .map(|g| g.index)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    ends.push(text.len());
    let full = window.text_system().shape_line(shared, font_size, runs, None);
    let mut cursor = full.cursor();
    let mut start = 0;
    ends.into_iter()
        .map(|end| {
            let line = (start..end, Arc::new(cursor.take_until(end)));
            start = end;
            line
        })
        .collect()
}

/// A point in the block flow to rewind to: emitted rows and decorations, page and write position.
#[derive(Clone, Copy)]
struct FlowMark {
    rows: usize,
    decorations: usize,
    page: usize,
    y: Pixels,
}

/// The visual line a paragraph must break before so no page holds only its first line (an orphan)
/// or only its last line (a widow); `None` when its natural page breaks are fine.
fn widow_orphan_break(rows: &[VisualRow]) -> Option<usize> {
    let n = rows.len();
    let mut breaks = (1..n).filter(|&i| rows[i].page_idx != rows[i - 1].page_idx);
    let first = breaks.next()?;
    let last = breaks.next_back().unwrap_or(first);
    match (first, last) {
        (1, _) => Some(0),
        (_, last) if last == n - 1 => Some(if n - 2 == 1 { 0 } else { n - 2 }),
        _ => None,
    }
}

pub fn build_document_layout(
    doc: &Document,
    fonts: &FontCatalog,
    scale: f32,
    insets: (Pixels, Pixels),
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> DocumentLayout {
    // A table of contents needs finished pagination for its page numbers, but its own
    // height feeds that pagination: iterate to a fixed point (bounded — entry count is
    // page-independent, only digit width can rewrap, and it converges in practice).
    if !doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::TableOfContents(_))) {
        return build_document_layout_once(doc, fonts, scale, insets, bounds, window, &BTreeMap::new());
    }
    let mut toc_pages: BTreeMap<usize, usize> = BTreeMap::new();
    let mut layout = build_document_layout_once(doc, fonts, scale, insets, bounds, window, &toc_pages);
    for _ in 0..2 {
        let mut next: BTreeMap<usize, usize> = BTreeMap::new();
        for row in &layout.rows {
            next.entry(row.block_idx).or_insert(row.page_idx);
        }
        if next == toc_pages {
            break;
        }
        toc_pages = next;
        layout = build_document_layout_once(doc, fonts, scale, insets, bounds, window, &toc_pages);
    }
    layout
}

fn build_document_layout_once(
    doc: &Document,
    fonts: &FontCatalog,
    scale: f32,
    insets: (Pixels, Pixels),
    bounds: Bounds<Pixels>,
    window: &mut Window,
    toc_pages: &BTreeMap<usize, usize>,
) -> DocumentLayout {
    let top_pad = px(Grid::CANVAS_TOP_PAD);
    let page_gap = px(Grid::PAGE_GAP);
    let page_w = px(doc.page_setup.width_pt * scale);
    let page_h = px(doc.page_setup.height_pt * scale);
    let page_x = page_left(bounds, insets, page_w);

    let m_top = px(doc.page_setup.margins.top_pt * scale);
    let m_bot = px(doc.page_setup.margins.bottom_pt * scale);
    let m_left = px(doc.page_setup.margins.left_pt * scale);
    let m_right = px(doc.page_setup.margins.right_pt * scale);
    let body_w = (page_w - m_left - m_right).max(px(8.0 * scale));

    let make_page = |page_idx: usize| -> PageVisual {
        let sy = bounds.origin.y + top_pad + (page_h + page_gap) * (page_idx as f32);
        let sheet_bounds = Bounds::new(point(page_x, sy), size(page_w, page_h));
        let body_bounds = Bounds::new(
            point(page_x + m_left, sy + m_top),
            size(body_w, (page_h - m_top - m_bot).max(px(100.0 * scale))),
        );
        let band_h = px((22.0 * scale).max(18.0 * scale));
        let col_gap = px(4.0 * scale);
        let col_w = (body_w - col_gap * 2.0) / 3.0;
        let hdr_y = sy + (m_top - band_h) * 0.52;
        let ftr_y = sy + page_h - m_bot + (m_bot - band_h) * 0.48;
        let cells_at = |y: Pixels| -> [Bounds<Pixels>; 3] {
            [0usize, 1, 2].map(|c| {
                Bounds::new(
                    point(page_x + m_left + (col_w + col_gap) * (c as f32), y),
                    size(col_w, band_h),
                )
            })
        };
        PageVisual {
            page_idx,
            sheet_bounds,
            body_bounds,
            header_cells: cells_at(hdr_y),
            footer_cells: cells_at(ftr_y),
        }
    };

    let mut pages = vec![make_page(0)];
    let mut rows: Vec<VisualRow> = Vec::new();
    let mut decorations: Vec<BlockSliceDecoration> = Vec::new();

    let mut cur_page = 0usize;
    let mut cursor_y = pages[0].body_bounds.origin.y;

    let advance_page = |pages: &mut Vec<PageVisual>, cur_page: &mut usize, cursor_y: &mut Pixels| {
        *cur_page += 1;
        while pages.len() <= *cur_page {
            pages.push(make_page(pages.len()));
        }
        *cursor_y = pages[*cur_page].body_bounds.origin.y;
    };

    let prefixes = doc.resolved_prefixes();
    let fallback_style = StyleDef::body();

    // Pagination rules lay a block out, check it, and when a rule fails rewind to a `FlowMark` and
    // lay it out once more with the fix (a forced break, or the keep-with-next run on a new page).
    let mark = |rows: &Vec<VisualRow>, decorations: &Vec<BlockSliceDecoration>, page: usize, y: Pixels| {
        FlowMark { rows: rows.len(), decorations: decorations.len(), page, y }
    };
    let mut keep_run: Option<(usize, FlowMark)> = None;
    let mut keep_run_moved = false;
    let mut forced_break: Option<usize> = None;
    let mut block_idx = 0;
    while let Some((block, prefix)) = doc.blocks.get(block_idx).zip(prefixes.get(block_idx)) {
        let block_mark = mark(&rows, &decorations, cur_page, cursor_y);
        let style = doc
            .styles
            .get(&block.style)
            .cloned()
            .unwrap_or_else(|| fallback_style.clone());

        if let BlockKind::Paragraph {
            page_break_before: true,
            ..
        } = &block.kind
            && (block_idx > 0 || cursor_y > pages[cur_page].body_bounds.origin.y)
        {
            advance_page(&mut pages, &mut cur_page, &mut cursor_y);
        }

        let at_top_of_page = (cursor_y - pages[cur_page].body_bounds.origin.y).abs() < px(1.);
        if !at_top_of_page {
            cursor_y += px(style.space_before_pt * scale);
        }

        match &block.kind {
            BlockKind::Paragraph { runs, .. } => {
                layout_paragraph_or_code(
                    doc,
                    block_idx,
                    block,
                    runs,
                    &style,
                    prefix.as_deref(),
                    fonts,
                    scale,
                    &mut pages,
                    &mut cur_page,
                    &mut cursor_y,
                    &advance_page,
                    &mut rows,
                    &mut decorations,
                    forced_break,
                    toc_pages,
                    window,
                );
            }
            BlockKind::Code(_) => {
                layout_paragraph_or_code(
                    doc,
                    block_idx,
                    block,
                    &[],
                    &style,
                    None,
                    fonts,
                    scale,
                    &mut pages,
                    &mut cur_page,
                    &mut cursor_y,
                    &advance_page,
                    &mut rows,
                    &mut decorations,
                    None,
                    toc_pages,
                    window,
                );
            }
            BlockKind::Checklist(_) | BlockKind::Math(_) | BlockKind::TableOfContents(_) => {
                layout_paragraph_or_code(
                    doc,
                    block_idx,
                    block,
                    &[],
                    &style,
                    None,
                    fonts,
                    scale,
                    &mut pages,
                    &mut cur_page,
                    &mut cursor_y,
                    &advance_page,
                    &mut rows,
                    &mut decorations,
                    None,
                    toc_pages,
                    window,
                );
            }
            BlockKind::Table(table) => {
                let font_size = px(11.0 * scale);
                let cell_lh = px((17.0 * scale).max(14.0 * scale));
                let (pad_x, pad_y) = (px(6.0 * scale), px(4.0 * scale));
                let table_w = pages[cur_page].body_bounds.size.width;
                let col_w = table_w / (table.cols.max(1) as f32);

                for r in 0..table.rows {
                    let is_header = r == 0 && table.header_row;
                    // Shape every cell of the row first: the row is as tall as its tallest cell.
                    let cells: Vec<(usize, Vec<WrappedLine>)> = (0..table.cols)
                        .map(|c| {
                            let cell_idx = r * table.cols + c;
                            let text = table.cell_text(cell_idx);
                            let runs = [TextRun {
                                len: text.len(),
                                font: Font {
                                    family: fonts.serif.clone(),
                                    weight: if is_header { GpuiFontWeight::SEMIBOLD } else { GpuiFontWeight::NORMAL },
                                    style: FontStyle::Normal,
                                    ..Default::default()
                                },
                                color: rgb(ChromeColors::PAPER_INK).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            }];
                            let runs = if text.is_empty() { &runs[..0] } else { &runs[..] };
                            (cell_idx, shape_wrapped(text, font_size, runs, col_w - pad_x * 2.0, window))
                        })
                        .collect();
                    let lines_total = cells.iter().map(|(_, l)| l.len()).max().unwrap_or(1).max(1);
                    let first_cell = r * table.cols;
                    let last_cell = r * table.cols + table.cols.saturating_sub(1);
                    let last_len = table.cell_text(last_cell).len();

                    // Emit the row in page-sized chunks: each chunk takes the cell lines
                    // that fit the current page, so a row taller than a page slices
                    // across pages instead of painting past the sheet.
                    let mut line_start = 0usize;
                    while line_start < lines_total {
                        let body = pages[cur_page].body_bounds;
                        let page_bot = body.origin.y + body.size.height;
                        let avail = page_bot - cursor_y - pad_y * 2.0;
                        let mut take = if avail < cell_lh {
                            0
                        } else {
                            (avail / cell_lh).floor() as usize
                        };
                        if take == 0 {
                            if cursor_y > body.origin.y {
                                advance_page(&mut pages, &mut cur_page, &mut cursor_y);
                                continue;
                            }
                            take = 1; // at a page top one line always lands
                        }
                        let take = take.min(lines_total - line_start);
                        let chunk_h = cell_lh * (take as f32) + pad_y * 2.0;
                        let table_x = body.origin.x;
                        let cols_vis = cells
                            .iter()
                            .enumerate()
                            .map(|(c, (cell_idx, wrapped))| {
                                let cell_bounds = Bounds::new(
                                    point(table_x + col_w * (c as f32), cursor_y),
                                    size(col_w, chunk_h),
                                );
                                let lines = wrapped
                                    .iter()
                                    .skip(line_start)
                                    .take(take)
                                    .enumerate()
                                    .map(|(i, (span, shaped))| {
                                        // Header cells are centred, body cells start at the padding.
                                        let slack = (col_w - pad_x * 2.0 - shaped.width).max(px(0.));
                                        let x = cell_bounds.origin.x + pad_x + if is_header { slack * 0.5 } else { px(0.) };
                                        let y = cursor_y + pad_y + cell_lh * (i as f32);
                                        CellLine { start: span.start, origin: point(x, y), shaped: shaped.clone() }
                                    })
                                    .collect();
                                TableCellVisual {
                                    cell_idx: *cell_idx,
                                    cell_bounds,
                                    text_len: table.cell_text(*cell_idx).len(),
                                    line_height: cell_lh,
                                    lines,
                                }
                            })
                            .collect();

                        rows.push(VisualRow {
                            block_idx,
                            page_idx: cur_page,
                            row_bounds: Bounds::new(point(table_x, cursor_y), size(table_w, chunk_h)),
                            line_height: cell_lh,
                            doc_start: DocPos::cell(block_idx, first_cell, 0),
                            doc_end: DocPos::cell(block_idx, last_cell, last_len),
                            is_soft_wrapped: false,
                            kind: VisualRowKind::TableRow {
                                cols: cols_vis,
                                is_header,
                            },
                        });
                        cursor_y += chunk_h;
                        line_start += take;
                    }
                }
            }
            BlockKind::Image(img) => {
                // One aspect-preserving factor fits the figure inside the body box on both
                // axes: a display size from a wider page (or a hand-edited vault file) must
                // never paint past the sheet or stretch when only the width clamps.
                let raw_w = px(img.display_width_pt * scale);
                let raw_h = px(img.display_height_pt * scale);
                let body_h = pages[cur_page].body_bounds.size.height;
                let fit = (body_w / raw_w.max(px(1.)))
                    .min(body_h / raw_h.max(px(1.)))
                    .min(1.0);
                let img_w = raw_w * fit;
                let img_h = raw_h * fit;
                let cap_extra = if img.alt_text.is_empty() {
                    px(0.)
                } else {
                    px(20.0 * scale)
                };
                let total_h = img_h + cap_extra + px(8.0 * scale);
                let page_bot =
                    pages[cur_page].body_bounds.origin.y + pages[cur_page].body_bounds.size.height;
                if (img.page_break_before && cursor_y > pages[cur_page].body_bounds.origin.y)
                    || (cursor_y + total_h > page_bot && cursor_y > pages[cur_page].body_bounds.origin.y)
                {
                    advance_page(&mut pages, &mut cur_page, &mut cursor_y);
                }
                let bx = pages[cur_page].body_bounds.origin.x;
                let bw = pages[cur_page].body_bounds.size.width;
                let ix = match img.align {
                    CoreAlign::Left | CoreAlign::Justify => bx,
                    CoreAlign::Center => bx + (bw - img_w) * 0.5,
                    CoreAlign::Right => bx + (bw - img_w),
                };
                let crop = img.crop.clamped();
                let image_bounds = Bounds::new(
                    point(ix + img_w * crop.left, cursor_y + px(4.0 * scale) + img_h * crop.top),
                    size(img_w * crop.width, img_h * crop.height),
                );
                let caption = (!img.alt_text.is_empty()).then(|| {
                    let cap_runs = vec![TextRun {
                        len: img.alt_text.len(),
                        font: Font {
                            family: fonts.sans.clone(),
                            weight: GpuiFontWeight::NORMAL,
                            style: FontStyle::Normal,
                            ..Default::default()
                        },
                        color: rgb(ChromeColors::PAPER_INK2).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }];
                    // Wrapped to the figure width: a long caption truncates at a word
                    // boundary instead of spilling past the page edges.
                    let shaped = shape_wrapped(
                        &img.alt_text,
                        px(12.5 * scale),
                        &cap_runs,
                        img_w.max(px(40.0 * scale)),
                        window,
                    )
                    .into_iter()
                    .next()
                    .map(|(_, line)| line)
                    .unwrap_or_else(|| {
                        Arc::new(window.text_system().shape_line(
                            SharedString::from(img.alt_text.clone()),
                            px(12.5 * scale),
                            &cap_runs,
                            None,
                        ))
                    });
                    (point(ix, image_bounds.origin.y + img_h + px(3.0 * scale)), shaped)
                });
                // Imported bytes become an image source once per layout (its hash is the cache
                // key); paint decodes it through GPUI's asset cache, never per frame.
                let source = (!img.asset_bytes.is_empty()).then(|| {
                    use parallax::gpui::ImageFormat;
                    let format = match img.asset_format.as_str() {
                        "jpeg" | "jpg" => ImageFormat::Jpeg,
                        "gif" => ImageFormat::Gif,
                        "bmp" => ImageFormat::Bmp,
                        "webp" => ImageFormat::Webp,
                        _ => ImageFormat::Png,
                    };
                    Arc::new(parallax::gpui::Image::from_bytes(format, img.asset_bytes.clone()))
                });
                rows.push(VisualRow {
                    block_idx,
                    page_idx: cur_page,
                    row_bounds: Bounds::new(point(bx, cursor_y), size(bw, total_h)),
                    line_height: img_h,
                    doc_start: DocPos::at(block_idx, 0),
                    doc_end: DocPos::at(block_idx, img.alt_text.len()),
                    is_soft_wrapped: false,
                    kind: VisualRowKind::Image {
                        image_bounds,
                        visual: img.visual,
                        source,
                        caption,
                    },
                });
                cursor_y += total_h;
            }
            BlockKind::Divider => {
                let div_h = px(18.0 * scale);
                let page_bot =
                    pages[cur_page].body_bounds.origin.y + pages[cur_page].body_bounds.size.height;
                if cursor_y + div_h > page_bot && cursor_y > pages[cur_page].body_bounds.origin.y {
                    advance_page(&mut pages, &mut cur_page, &mut cursor_y);
                }
                let bx = pages[cur_page].body_bounds.origin.x;
                let bw = pages[cur_page].body_bounds.size.width;
                rows.push(VisualRow {
                    block_idx,
                    page_idx: cur_page,
                    row_bounds: Bounds::new(point(bx, cursor_y), size(bw, div_h)),
                    line_height: div_h,
                    doc_start: DocPos::at(block_idx, 0),
                    doc_end: DocPos::at(block_idx, 0),
                    is_soft_wrapped: false,
                    kind: VisualRowKind::Divider {
                        y_mid: cursor_y + div_h * 0.5,
                        x_start: bx,
                        width: bw,
                    },
                });
                cursor_y += div_h;
            }
        }

        cursor_y += px(style.space_after_pt * scale);

        let rewind = |m: FlowMark, rows: &mut Vec<VisualRow>, decorations: &mut Vec<BlockSliceDecoration>, page: &mut usize, y: &mut Pixels| {
            rows.truncate(m.rows);
            decorations.truncate(m.decorations);
            *page = m.page;
            *y = m.y;
        };
        // Widows and orphans: re-lay a paragraph once with an earlier page break.
        if forced_break.is_none()
            && matches!(block.kind, BlockKind::Paragraph { .. })
            && let Some(line) = widow_orphan_break(&rows[block_mark.rows..])
        {
            rewind(block_mark, &mut rows, &mut decorations, &mut cur_page, &mut cursor_y);
            forced_break = Some(line);
            continue;
        }
        forced_break = None;

        // Keep with next: a run of keep-with-next blocks starts on the page where the block after
        // it starts, unless the run already starts a page or a page break separates them on purpose.
        let breaks_page = matches!(block.kind, BlockKind::Paragraph { page_break_before: true, .. });
        match keep_run {
            None if style.keep_with_next => keep_run = Some((block_idx, block_mark)),
            Some(_) if style.keep_with_next => {}
            Some((start, run_mark)) => {
                keep_run = None;
                let run_page = rows.get(run_mark.rows).map(|r| r.page_idx);
                let next_page = rows.get(block_mark.rows).map(|r| r.page_idx);
                let run_at_top = (run_mark.y - pages[run_mark.page].body_bounds.origin.y).abs() < px(1.);
                if !std::mem::take(&mut keep_run_moved) && !breaks_page && !run_at_top && run_page != next_page {
                    rewind(run_mark, &mut rows, &mut decorations, &mut cur_page, &mut cursor_y);
                    advance_page(&mut pages, &mut cur_page, &mut cursor_y);
                    keep_run_moved = true;
                    block_idx = start;
                    continue;
                }
            }
            None => {}
        }
        block_idx += 1;
    }
    // Rewinds can leave pages created for content that moved; keep only pages in use.
    pages.truncate(cur_page + 1);

    DocumentLayout {
        bounds,
        insets,
        scale,
        pages,
        rows,
        decorations,
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_paragraph_or_code(
    doc: &Document,
    block_idx: usize,
    block: &Block,
    doc_runs: &[InlineRun],
    style: &StyleDef,
    prefix: Option<&str>,
    fonts: &FontCatalog,
    scale: f32,
    pages: &mut Vec<PageVisual>,
    cur_page: &mut usize,
    cursor_y: &mut Pixels,
    advance_page: &impl Fn(&mut Vec<PageVisual>, &mut usize, &mut Pixels),
    rows: &mut Vec<VisualRow>,
    decorations: &mut Vec<BlockSliceDecoration>,
    forced_break: Option<usize>,
    toc_pages: &BTreeMap<usize, usize>,
    window: &mut Window,
) {
    let is_code = matches!(block.kind, BlockKind::Code(_));
    let is_checklist = matches!(block.kind, BlockKind::Checklist(_));
    let is_math = matches!(block.kind, BlockKind::Math(_));
    let is_toc = matches!(block.kind, BlockKind::TableOfContents(_));
    let code_language = match &block.kind {
        BlockKind::Code(code) => code.language.clone(),
        _ => String::new(),
    };
    let first_row = rows.len();
    let show_line_nums = matches!(&block.kind, BlockKind::Code(c) if c.show_line_numbers);

    let pad = px(style.decoration.padding_pt * scale);
    let accent_inset = if style.decoration.left_accent_rgb.is_some() {
        px((style.decoration.left_accent_pt + 6.0) * scale)
    } else {
        px(0.)
    };
    let indent = px(doc.effective_indent_pt(block_idx) * scale);
    let align = if is_math { CoreAlign::Center } else { doc.effective_align(block_idx) };
    let code_gutter = if show_line_nums {
        px(28.0 * scale)
    } else {
        px(0.)
    };

    let base_font_size = px(style.font_size_pt * scale);
    let line_height = px((style.font_size_pt * style.line_height * scale).max(15.0 * scale));
    let base_family = if is_code {
        fonts.mono.clone()
    } else {
        fonts.family_for(&style.font_family)
    };
    let base_weight = map_weight(style.font_weight);
    let base_italic = style.italic;
    let base_color: Hsla = rgb(style.text_rgb).into();

    // Shape optional marker (`•  `, `1.  `, `Q1. `) once for line 0
    let shaped_prefix = prefix.filter(|p| !p.is_empty()).map(|p_str| {
        let p_runs = vec![TextRun {
            len: p_str.len(),
            font: Font {
                family: base_family.clone(),
                weight: if style.numbering.is_some() {
                    GpuiFontWeight::BOLD
                } else {
                    base_weight
                },
                style: FontStyle::Normal,
                ..Default::default()
            },
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        Arc::new(window.text_system().shape_line(
            SharedString::from(p_str.to_string()),
            base_font_size,
            &p_runs,
            None,
        ))
    });
    let inline_prefix_w = if style.numbering.is_some() {
        shaped_prefix.as_ref().map_or(px(0.), |s| s.width)
    } else {
        px(0.)
    };

    // Checklist lines each carry their own ☐/☑ marker (shaped once per item, like the
    // paragraph prefix but per line): text starts after the marker on every item line.
    let checklist_prefixes: Vec<Option<Arc<ShapedLine>>> = if is_checklist {
        let items = match &block.kind {
            BlockKind::Checklist(list) => &list.items[..],
            _ => &[],
        };
        items
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let marker = everyword_core::ChecklistBlock::marker(items, i);
                let m_runs = vec![TextRun {
                    len: marker.len(),
                    font: Font { family: base_family.clone(), weight: base_weight, style: FontStyle::Normal, ..Default::default() },
                    color: base_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                Some(Arc::new(window.text_system().shape_line(
                    SharedString::from(marker),
                    base_font_size,
                    &m_runs,
                    None,
                )))
            })
            .collect()
    } else {
        Vec::new()
    };

    let has_deco = style.decoration.background_rgb.is_some()
        || style.decoration.left_accent_rgb.is_some()
        || style.decoration.border_rgb.is_some();

    let full_text = match &block.kind {
        BlockKind::TableOfContents(toc) => {
            let entries = doc.toc_entries(toc, &|idx| toc_pages.get(&idx).copied());
            if entries.is_empty() {
                "No headings yet".to_string()
            } else {
                entries.iter().map(|e| e.line(toc.show_page_numbers)).collect::<Vec<_>>().join("\n")
            }
        }
        _ => block.plain_text(),
    };
    let raw_lines: Vec<&str> = if full_text.is_empty() {
        vec![""]
    } else {
        full_text.split('\n').collect()
    };

    let mut slice_page = *cur_page;
    let mut slice_top: Option<Pixels> = None;
    let mut slice_bot = *cursor_y;
    let mut text_cursor = 0usize;

    let flush_deco = |decorations: &mut Vec<BlockSliceDecoration>,
                      pages: &[PageVisual],
                      p_idx: usize,
                      top: Option<Pixels>,
                      bot: Pixels| {
        if !has_deco {
            return;
        }
        let Some(top_y) = top else {
            return;
        };
        let body = pages[p_idx].body_bounds;
        let deco_bounds = Bounds::new(
            point(body.origin.x, top_y - pad),
            size(body.size.width, (bot - top_y) + pad * 2.0),
        );
        decorations.push(BlockSliceDecoration {
            bounds: deco_bounds,
            background_rgb: style.decoration.background_rgb,
            left_accent: style
                .decoration
                .left_accent_rgb
                .map(|c| (c, style.decoration.left_accent_pt)),
            border: style
                .decoration
                .border_rgb
                .map(|c| (c, style.decoration.border_pt)),
        });
    };

    if has_deco {
        *cursor_y += pad;
    }

    for (raw_line_idx, raw_line) in raw_lines.iter().enumerate() {
        let line_len = raw_line.len();
        let first_line_prefix_w = if is_checklist {
            checklist_prefixes.get(raw_line_idx).and_then(Option::as_ref).map_or(px(0.), |shaped| shaped.width)
        } else if raw_line_idx == 0 {
            inline_prefix_w
        } else {
            px(0.)
        };

        let body_w = pages[*cur_page].body_bounds.size.width;
        let base_text_w =
            (body_w - pad * 2.0 - accent_inset - indent - code_gutter).max(px(60.0 * scale));
        let wrap_w = (base_text_w - first_line_prefix_w).max(px(50.0 * scale));

        let mut runs: Vec<TextRun> = Vec::new();
        if line_len > 0 {
            if is_code {
                for (span, kind) in highlight_code_line_for(&code_language, raw_line) {
                    runs.push(TextRun {
                        len: span.len(),
                        font: Font {
                            family: fonts.mono.clone(),
                            weight: if kind == everyword_core::SyntaxKind::Keyword {
                                GpuiFontWeight::SEMIBOLD
                            } else {
                                GpuiFontWeight::NORMAL
                            },
                            style: if kind == everyword_core::SyntaxKind::Comment {
                                FontStyle::Italic
                            } else {
                                FontStyle::Normal
                            },
                            ..Default::default()
                        },
                        color: rgb(kind.color_rgb()).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
            } else if is_checklist || is_math || is_toc {
                let done = is_checklist
                    && match &block.kind {
                        BlockKind::Checklist(list) => list.items.get(raw_line_idx).is_some_and(|item| item.done),
                        _ => false,
                    };
                let color: Hsla = if done { rgb(ChromeColors::PAPER_INK2).into() } else { base_color };
                runs.push(TextRun {
                    len: line_len,
                    font: Font {
                        family: base_family.clone(),
                        weight: base_weight,
                        style: if is_math || base_italic { FontStyle::Italic } else { FontStyle::Normal },
                        ..Default::default()
                    },
                    color,
                    background_color: None,
                    underline: None,
                    // A ticked item reads as done at a glance, as Pages' checklists do.
                    strikethrough: done.then(|| StrikethroughStyle {
                        color: Some(color),
                        thickness: px(1.),
                    }),
                });
            } else {
                append_styled_runs_for_slice(
                    doc_runs,
                    text_cursor..(text_cursor + line_len),
                    raw_line_idx == 0 && style.drop_cap,
                    fonts,
                    &base_family,
                    base_weight,
                    base_italic,
                    base_color,
                    &mut runs,
                );
            }
        }

        let row_font_size = if raw_line_idx == 0 && style.drop_cap && line_len > 0 {
            base_font_size * 1.12
        } else {
            base_font_size
        };

        let wrapped = shape_wrapped(raw_line, row_font_size, &runs, wrap_w, window);
        let line_count = wrapped.len();
        for (sub_idx, (span, sub_shaped)) in wrapped.into_iter().enumerate() {
            let (prev_split, split_end) = (span.start, span.end);
            let is_soft_wrapped = sub_idx + 1 < line_count;
            let sub_len = split_end - prev_split;
            let has_trailing_wrap_space = is_soft_wrapped
                && raw_line
                    .get(prev_split..split_end)
                    .is_some_and(|s| s.ends_with(' '));

            let page_bot =
                pages[*cur_page].body_bounds.origin.y + pages[*cur_page].body_bounds.size.height;
            let forced = forced_break == Some(rows.len() - first_row);
            if (forced || *cursor_y + line_height > page_bot)
                && *cursor_y > pages[*cur_page].body_bounds.origin.y
            {
                flush_deco(decorations, pages, slice_page, slice_top, slice_bot);
                advance_page(pages, cur_page, cursor_y);
                if has_deco {
                    *cursor_y += pad;
                }
                slice_page = *cur_page;
                slice_top = None;
            }

            if slice_top.is_none() {
                slice_top = Some(*cursor_y);
            }

            let body = pages[*cur_page].body_bounds;
            let base_x = body.origin.x + pad + accent_inset + indent + code_gutter;
            let prefix_shift = if is_checklist {
                if sub_idx == 0 { first_line_prefix_w } else { px(0.) }
            } else if raw_line_idx == 0 && sub_idx == 0 {
                inline_prefix_w
            } else {
                px(0.)
            };
            let text_origin = point(base_x + prefix_shift, *cursor_y);
            let text_width = (base_text_w - prefix_shift).max(px(40.0 * scale));

            // Compute exact inter-word justification on soft-wrapped lines when `CoreAlign::Justify` is active.
            let justified = if !is_code && align == CoreAlign::Justify && is_soft_wrapped {
                let slice_str = raw_line.get(prev_split..split_end).unwrap_or("");
                build_justified_row(&sub_shaped, slice_str, text_width)
            } else {
                None
            };

            let line_prefix = if is_checklist {
                checklist_prefixes.get(raw_line_idx).and_then(Option::as_ref)
            } else if raw_line_idx == 0 {
                shaped_prefix.as_ref()
            } else {
                None
            };
            let marker = if sub_idx == 0 {
                line_prefix.map(|sp| {
                    let mx = if is_checklist || style.numbering.is_some() {
                        base_x
                    } else {
                        (base_x - px(14.0 * scale)).max(body.origin.x)
                    };
                    (point(mx, *cursor_y), sp.clone())
                })
            } else {
                None
            };

            let code_gutter_num = if show_line_nums && sub_idx == 0 {
                let num_str = format!("{}", raw_line_idx + 1);
                let g_runs = vec![TextRun {
                    len: num_str.len(),
                    font: Font {
                        family: fonts.mono.clone(),
                        weight: GpuiFontWeight::NORMAL,
                        style: FontStyle::Normal,
                        ..Default::default()
                    },
                    color: rgb(ChromeColors::GHOST).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let g_shaped = Arc::new(window.text_system().shape_line(
                    SharedString::from(num_str),
                    px(9.5 * scale),
                    &g_runs,
                    None,
                ));
                Some((
                    point(body.origin.x + pad + accent_inset, *cursor_y),
                    g_shaped,
                ))
            } else {
                None
            };

            let seg_start = text_cursor + prev_split;
            let seg_end = text_cursor + split_end;
            rows.push(VisualRow {
                block_idx,
                page_idx: *cur_page,
                row_bounds: Bounds::new(
                    point(body.origin.x, *cursor_y),
                    size(body.size.width, line_height),
                ),
                line_height,
                doc_start: DocPos::at(block_idx, seg_start),
                doc_end: DocPos::at(block_idx, seg_end),
                is_soft_wrapped,
                kind: VisualRowKind::Text {
                    text_origin,
                    text_width,
                    align,
                    text_start: seg_start,
                    text_len: sub_len,
                    has_trailing_wrap_space,
                    shaped: sub_shaped,
                    justified,
                    marker,
                    code_gutter_num,
                },
            });

            *cursor_y += line_height;
            slice_bot = *cursor_y;
        }

        text_cursor += line_len + 1;
    }

    flush_deco(decorations, pages, slice_page, slice_top, slice_bot);
    if has_deco {
        *cursor_y += pad;
    }
}

/// Splits a soft-wrapped `ShapedLine` at interior ASCII word spaces and distributes slack `(text_width - natural_width)`
/// across every inter-word gap so the rightmost word lands flush on `text_width` with zero glyph distortion.
fn build_justified_row(
    sub_shaped: &ShapedLine,
    slice_str: &str,
    text_width: Pixels,
) -> Option<JustifiedRow> {
    let trimmed = slice_str.trim_end_matches(' ');
    let trimmed_len = trimmed.len();
    if trimmed_len == 0 {
        return None;
    }
    let space_offsets: Vec<usize> = trimmed
        .bytes()
        .enumerate()
        .filter_map(|(i, b)| (i > 0 && b == b' ').then_some(i))
        .collect();
    if space_offsets.is_empty() {
        return None;
    }
    let natural_w = sub_shaped.x_for_index(trimmed_len);
    let slack = text_width - natural_w;
    if slack <= px(0.5) || slack > text_width * 0.42 {
        return None;
    }
    let extra_per_space = slack / (space_offsets.len() as f32);
    let mut cur = sub_shaped.cursor();
    let mut words = Vec::with_capacity(space_offsets.len() + 1);
    let mut seg_start = 0usize;
    for (k, &sp_idx) in space_offsets.iter().enumerate() {
        let split_at = sp_idx + 1;
        let piece = Arc::new(cur.take_until(split_at));
        let x_offset = sub_shaped.x_for_index(seg_start) + extra_per_space * (k as f32);
        words.push(JustifiedWord {
            x_offset,
            shaped: piece,
        });
        seg_start = split_at;
    }
    if seg_start < trimmed_len {
        let piece = Arc::new(cur.take_until(trimmed_len));
        let x_offset =
            sub_shaped.x_for_index(seg_start) + extra_per_space * (space_offsets.len() as f32);
        words.push(JustifiedWord {
            x_offset,
            shaped: piece,
        });
    }
    Some(JustifiedRow {
        extra_per_space,
        space_offsets,
        words,
    })
}

#[allow(clippy::too_many_arguments)]
fn append_styled_runs_for_slice(
    doc_runs: &[InlineRun],
    slice: Range<usize>,
    drop_cap_first_char: bool,
    fonts: &FontCatalog,
    base_family: &SharedString,
    base_weight: GpuiFontWeight,
    base_italic: bool,
    base_color: Hsla,
    out: &mut Vec<TextRun>,
) {
    let mut cursor = 0usize;
    for run in doc_runs {
        let run_end = cursor + run.text.len();
        let overlap_start = slice.start.max(cursor);
        let overlap_end = slice.end.min(run_end);
        if overlap_start < overlap_end {
            let fmt = &run.format;
            let is_code = fmt.has(FormatFlag::InlineCode);
            let family = if is_code {
                fonts.mono.clone()
            } else if let Some(custom_fam) = &fmt.font_family {
                fonts.family_for(custom_fam)
            } else {
                base_family.clone()
            };
            let bold = fmt.has(FormatFlag::Bold);
            let italic = base_italic || fmt.has(FormatFlag::Italic);
            let background_color: Option<Hsla> = fmt
                .highlight_rgb
                .or(is_code.then_some(ChromeColors::PAPER_WELL))
                .map(|hex| rgb(hex).into());
            let color: Hsla = if let Some(hex) = fmt.text_rgb {
                rgb(hex).into()
            } else if fmt.link.is_some() {
                // Links wear the brand violet unless the run carries its own colour.
                rgb(ChromeColors::VIOLET_BTN).into()
            } else if fmt.char_style == CharacterStyle::Accent {
                rgb(ChromeColors::VIOLET_BTN).into()
            } else {
                base_color
            };

            let len = overlap_end - overlap_start;
            if drop_cap_first_char && overlap_start == 0 {
                let first_len = run.text.chars().next().map_or(1, char::len_utf8).min(len);
                out.push(TextRun {
                    len: first_len,
                    font: Font {
                        family: family.clone(),
                        weight: GpuiFontWeight::BOLD,
                        style: FontStyle::Normal,
                        ..Default::default()
                    },
                    color: rgb(ChromeColors::VIOLET_BTN).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
                if len > first_len {
                    out.push(TextRun {
                        len: len - first_len,
                        font: Font {
                            family,
                            weight: if bold { GpuiFontWeight::BOLD } else { base_weight },
                            style: if italic {
                                FontStyle::Italic
                            } else {
                                FontStyle::Normal
                            },
                            ..Default::default()
                        },
                        color,
                        background_color,
                        underline: (fmt.underline || fmt.link.is_some()).then(|| UnderlineStyle {
                            color: Some(color),
                            thickness: px(1.),
                            wavy: false,
                        }),
                        strikethrough: fmt.strikethrough.then(|| StrikethroughStyle {
                            color: Some(color),
                            thickness: px(1.),
                        }),
                    });
                }
            } else {
                out.push(TextRun {
                    len,
                    font: Font {
                        family,
                        weight: if bold { GpuiFontWeight::BOLD } else { base_weight },
                        style: if italic {
                            FontStyle::Italic
                        } else {
                            FontStyle::Normal
                        },
                        ..Default::default()
                    },
                    color,
                    background_color,
                    underline: (fmt.underline || fmt.link.is_some()).then(|| UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    strikethrough: fmt.strikethrough.then(|| StrikethroughStyle {
                        color: Some(color),
                        thickness: px(1.),
                    }),
                });
            }
        }
        cursor = run_end;
    }
}

/// One zigzag squiggle segment from `x1` to `x2` at baseline `y` (3px teeth, alternating).
fn paint_squiggle_segment(x1: Pixels, x2: Pixels, y: Pixels, color: Hsla, window: &mut Window) {
    let mut x = x1;
    let mut tooth = 0u32;
    while x < x2 {
        let w = px(3.).min(x2 - x);
        let dy = if tooth.is_multiple_of(2) { px(0.) } else { px(1.5) };
        window.paint_quad(fill(Bounds::new(point(x, y + dy), size(w, px(1.2))), color));
        x += w;
        tooth += 1;
    }
}

/// The squiggle under a diagnostic range on one row: same geometry as the selection
/// highlight, painted as teeth along the baseline instead of a filled quad.
fn paint_row_squiggle(
    row: &VisualRow,
    start: DocPos,
    end: DocPos,
    color: Hsla,
    window: &mut Window,
) {
    match &row.kind {
        VisualRowKind::Text {
            text_origin,
            text_width,
            align,
            text_start,
            text_len,
            shaped,
            justified,
            ..
        } => {
            let row_s = *text_start;
            let row_e = *text_start + *text_len;
            let s_off = if row.block_idx == start.block_idx {
                start.offset
            } else {
                0
            };
            let e_off = if row.block_idx == end.block_idx {
                end.offset
            } else {
                usize::MAX
            };
            if e_off <= row_s || s_off >= row_e {
                return;
            }
            let local_s = s_off.saturating_sub(row_s).min(*text_len);
            let local_e = e_off.saturating_sub(row_s).min(*text_len);
            let (x1, x2) = if let Some(j) = justified {
                (
                    text_origin.x + j.x_for_local(shaped, local_s),
                    text_origin.x + j.x_for_local(shaped, local_e),
                )
            } else {
                let draw_x = aligned_x(text_origin.x, *text_width, shaped.width, *align);
                (
                    draw_x + shaped.x_for_index(local_s),
                    draw_x + shaped.x_for_index(local_e),
                )
            };
            paint_squiggle_segment(
                x1,
                x2,
                text_origin.y + row.line_height * 0.82,
                color,
                window,
            );
        }
        VisualRowKind::TableRow { cols, .. } => {
            for cell in cols {
                let ls = if start.block_idx == row.block_idx && start.cell_idx == cell.cell_idx {
                    start.offset.min(cell.text_len)
                } else if start.block_idx == row.block_idx && start.cell_idx > cell.cell_idx {
                    continue;
                } else if start.block_idx < row.block_idx {
                    0
                } else {
                    continue;
                };
                let le = if end.block_idx == row.block_idx && end.cell_idx == cell.cell_idx {
                    end.offset.min(cell.text_len)
                } else if end.block_idx == row.block_idx && end.cell_idx < cell.cell_idx {
                    continue;
                } else if end.block_idx > row.block_idx {
                    cell.text_len
                } else {
                    continue;
                };
                for (i, line) in cell.lines.iter().enumerate() {
                    let span = cell.line_span(i);
                    let (a, b) = (ls.max(span.start), le.min(span.end));
                    if a < b {
                        let x1 = line.origin.x + line.shaped.x_for_index(a - line.start);
                        let x2 = line.origin.x + line.shaped.x_for_index(b - line.start);
                        paint_squiggle_segment(
                            x1,
                            x2,
                            line.origin.y + cell.line_height * 0.82,
                            color,
                            window,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}

fn paint_row_selection(
    row: &VisualRow,
    sel_start: DocPos,
    sel_end: DocPos,
    color: Hsla,
    window: &mut Window,
) {
    if row.block_idx < sel_start.block_idx || row.block_idx > sel_end.block_idx {
        return;
    }

    match &row.kind {
        VisualRowKind::Text {
            text_origin,
            text_width,
            align,
            text_start,
            text_len,
            shaped,
            justified,
            ..
        } => {
            let row_s = *text_start;
            let row_e = *text_start + *text_len;
            let s_off = if row.block_idx == sel_start.block_idx {
                sel_start.offset
            } else {
                0
            };
            let e_off = if row.block_idx == sel_end.block_idx {
                sel_end.offset
            } else {
                usize::MAX
            };
            if e_off < row_s || s_off > row_e {
                return;
            }
            if s_off == row_e && row.is_soft_wrapped {
                return;
            }
            let local_s = s_off.saturating_sub(row_s).min(*text_len);
            let local_e = e_off.saturating_sub(row_s).min(*text_len);
            let (x1, x2) = if let Some(j) = justified {
                (
                    text_origin.x + j.x_for_local(shaped, local_s),
                    text_origin.x + j.x_for_local(shaped, local_e),
                )
            } else {
                let draw_x = aligned_x(text_origin.x, *text_width, shaped.width, *align);
                (
                    draw_x + shaped.x_for_index(local_s),
                    draw_x + shaped.x_for_index(local_e),
                )
            };
            let extra = if e_off > row_e && !row.is_soft_wrapped {
                px(6.)
            } else {
                px(0.)
            };
            let w = (x2 - x1 + extra).max(if local_s < local_e || extra > px(0.) {
                px(4.)
            } else {
                px(0.)
            });
            if w > px(0.) {
                window.paint_quad(fill(
                    Bounds::new(point(x1, text_origin.y), size(w, row.line_height)),
                    color,
                ));
            }
        }
        VisualRowKind::TableRow { cols, .. } => {
            for cell in cols {
                let c_start = DocPos::cell(row.block_idx, cell.cell_idx, 0);
                let c_end = DocPos::cell(row.block_idx, cell.cell_idx, cell.text_len);
                if sel_end < c_start || sel_start > c_end {
                    continue;
                }
                let ls = if sel_start.block_idx == row.block_idx && sel_start.cell_idx == cell.cell_idx
                {
                    sel_start.offset.min(cell.text_len)
                } else {
                    0
                };
                let le = if sel_end.block_idx == row.block_idx && sel_end.cell_idx == cell.cell_idx {
                    sel_end.offset.min(cell.text_len)
                } else {
                    cell.text_len
                };
                for (i, line) in cell.lines.iter().enumerate() {
                    let span = cell.line_span(i);
                    let (a, b) = (ls.max(span.start), le.min(span.end));
                    if a < b {
                        let x1 = line.origin.x + line.shaped.x_for_index(a - line.start);
                        let x2 = line.origin.x + line.shaped.x_for_index(b - line.start);
                        window.paint_quad(fill(
                            Bounds::new(point(x1, line.origin.y), size((x2 - x1).max(px(4.)), cell.line_height)),
                            color,
                        ));
                    }
                }
            }
        }
        VisualRowKind::Image { image_bounds, .. } => {
            window.paint_quad(quad(
                *image_bounds,
                Corners::all(px(4.)),
                color,
                Edges::all(px(2.)),
                rgb(ChromeColors::VIOLET),
                BorderStyle::Solid,
            ));
        }
        VisualRowKind::Divider {
            x_start,
            y_mid,
            width,
        } => {
            window.paint_quad(fill(
                Bounds::new(point(*x_start, *y_mid - px(4.)), size(*width, px(8.))),
                color,
            ));
        }
    }
}

/// `paper.tsx`'s `Ghost` drawings, in a 200 × 112 box: each figure kind is a few rectilinear strokes.
/// `(origin, path)` pairs: an SVG-style path of `M`, `h`, `v`, `H`, `V` and `z` commands drawn at a
/// vertical offset.
const GHOSTS: [(ImageVisualKind, &[(f32, &str)]); 4] = [
    (
        ImageVisualKind::CircuitSchematic,
        &[
            (12., "M24 10h28M82 10h26M138 10h38M52 2h30v16H52zM108 2h30v16h-30z"),
            (36., "M24 10h28M82 10h26M138 10h38M52 2h30v16H52zM108 2h30v16h-30z"),
            (60., "M24 10h28M82 10h26M138 10h38M52 2h30v16H52zM108 2h30v16h-30z"),
            (84., "M24 10h28M82 10h26M138 10h38M52 2h30v16H52zM108 2h30v16h-30z"),
        ],
    ),
    (
        ImageVisualKind::ArchitectureDiagram,
        &[(0., "M82 12h36v20H82zM26 76h36v20H26zM82 76h36v20H82zM138 76h36v20h-36zM100 32v22M44 76V54h112v22M100 54v22")],
    ),
    (
        ImageVisualKind::External,
        &[(24., "M16 84 L64 30 L102 66 L128 42 L184 84zM58 22h16v16H58z")],
    ),
    (
        ImageVisualKind::WaveformPlot,
        &[
            (16., "M20 18h20V2h24v16h28V2h16v16h36V2h20v16h16"),
            (46., "M20 18h36V2h40v16h20V2h44v16"),
            (76., "M20 2h28v16h52V2h24v16h36V2h20"),
        ],
    ),
];
const GHOST_BOX: (f32, f32) = (200., 112.);
/// `.fig svg`: ghost strokes 1.4 wide at the drawing's own scale.
const GHOST_STROKE: f32 = 1.4;

/// The polylines of one ghost path: `M` starts a line, `h`/`v`/`H`/`V` extend it, `z` closes it.
fn ghost_polylines(path: &str) -> Vec<Vec<(f32, f32)>> {
    let mut lines: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut chars = path.chars().peekable();
    let number = |chars: &mut std::iter::Peekable<std::str::Chars>| -> f32 {
        let mut text = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() || c == '.' || (c == '-' && text.is_empty()) {
                text.push(c);
                chars.next();
            } else if c == ' ' && text.is_empty() {
                chars.next();
            } else {
                break;
            }
        }
        text.parse().unwrap_or(0.)
    };
    while let Some(cmd) = chars.next() {
        let at = lines.last().and_then(|l| l.last()).copied().unwrap_or((0., 0.));
        match cmd {
            'M' => {
                let x = number(&mut chars);
                let y = number(&mut chars);
                lines.push(vec![(x, y)]);
            }
            'h' | 'H' | 'v' | 'V' => {
                let n = number(&mut chars);
                let next = match cmd {
                    'h' => (at.0 + n, at.1),
                    'H' => (n, at.1),
                    'v' => (at.0, at.1 + n),
                    _ => (at.0, n),
                };
                if let Some(line) = lines.last_mut() {
                    line.push(next);
                }
            }
            'z' => {
                if let Some(line) = lines.last_mut()
                    && let Some(&first) = line.first()
                {
                    line.push(first);
                }
            }
            _ => {}
        }
    }
    lines
}

/// Paints a figure as the design draws it: the ghost drawing in `.fig`'s paper well, fitted to
/// `bounds` (`xMidYMid meet`).
pub(crate) fn paint_vector_figure(bounds: Bounds<Pixels>, visual: ImageVisualKind, window: &mut Window) {
    window.paint_quad(quad(
        bounds,
        Corners::all(px(4.)),
        rgb(ChromeColors::PAPER_WELL),
        Edges::all(px(0.)),
        transparent_black(),
        BorderStyle::Solid,
    ));
    let fit = (bounds.size.width.as_f32() / GHOST_BOX.0).min(bounds.size.height.as_f32() / GHOST_BOX.1);
    let origin = point(
        bounds.origin.x + (bounds.size.width - px(GHOST_BOX.0 * fit)) * 0.5,
        bounds.origin.y + (bounds.size.height - px(GHOST_BOX.1 * fit)) * 0.5,
    );
    let stroke: Hsla = rgb(ChromeColors::GHOST).into();
    let Some((_, paths)) = GHOSTS.iter().find(|(kind, _)| *kind == visual) else {
        return;
    };
    for (dy, path) in *paths {
        for line in ghost_polylines(path) {
            let mut pb = PathBuilder::stroke(px((GHOST_STROKE * fit).max(0.75)));
            for (i, &(x, y)) in line.iter().enumerate() {
                let p = point(origin.x + px(x * fit), origin.y + px((y + dy) * fit));
                if i == 0 { pb.move_to(p) } else { pb.line_to(p) }
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, stroke);
            }
        }
    }
}

/// `.sheets`: pages centre in the desk the docked panels leave, never closer than a gutter to them.
fn page_left(bounds: Bounds<Pixels>, (left, right): (Pixels, Pixels), page_w: Pixels) -> Pixels {
    let free = bounds.size.width - left - right;
    bounds.origin.x + left + ((free - page_w) * 0.5).max(px(Grid::PAGE_GUTTER))
}

fn aligned_x(origin_x: Pixels, align_width: Pixels, line_width: Pixels, align: CoreAlign) -> Pixels {
    match align {
        CoreAlign::Left | CoreAlign::Justify => origin_x,
        CoreAlign::Center => origin_x + (align_width - line_width) * 0.5,
        CoreAlign::Right => origin_x + (align_width - line_width),
    }
}

pub fn map_weight(weight: FontWeight) -> GpuiFontWeight {
    match weight {
        FontWeight::Regular => GpuiFontWeight::NORMAL,
        FontWeight::Medium => GpuiFontWeight::MEDIUM,
        FontWeight::SemiBold => GpuiFontWeight::SEMIBOLD,
        FontWeight::Bold => GpuiFontWeight::BOLD,
    }
}

fn map_align(align: CoreAlign) -> TextAlign {
    match align {
        CoreAlign::Left | CoreAlign::Justify => TextAlign::Left,
        CoreAlign::Center => TextAlign::Center,
        CoreAlign::Right => TextAlign::Right,
    }
}

/// Finds word boundaries around `offset` for double-click word selection.
pub fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let clamped = text.floor_char_boundary(offset.min(text.len()));
    let start = text[..clamped]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map(|(i, _)| i)
        .unwrap_or(clamped);
    let end = text[clamped..]
        .char_indices()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map(|(i, c)| clamped + i + c.len_utf8())
        .unwrap_or(clamped);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    // remaining_page_space_pt is the budget the image fit check trusts: it must report
    // the space actually left on the caret's page, never an invented minimum.
    #[test]
    fn remaining_space_is_the_space_there_is() {
        let doc = everyword_core::Document::new(
            "t",
            "T",
            everyword_core::StyleSet::default_presets(),
        );
        let zero_rect = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(0.)));
        for (name, row_y, row_h, expected_pt) in [
            ("five points left", 90.0_f32, 5.0_f32, 5.0_f32),
            ("past the bottom", 95.0, 20.0, 0.0),
        ] {
            let layout = DocumentLayout {
                scale: 1.0,
                pages: vec![PageVisual {
                    page_idx: 0,
                    sheet_bounds: zero_rect,
                    body_bounds: Bounds::new(point(px(0.), px(0.)), size(px(400.), px(100.))),
                    header_cells: [zero_rect; 3],
                    footer_cells: [zero_rect; 3],
                }],
                rows: vec![VisualRow {
                    block_idx: 0,
                    page_idx: 0,
                    row_bounds: Bounds::new(point(px(0.), px(row_y)), size(px(400.), px(row_h))),
                    line_height: px(row_h),
                    doc_start: DocPos::at(0, 0),
                    doc_end: DocPos::at(0, 10),
                    is_soft_wrapped: false,
                    kind: VisualRowKind::Divider { y_mid: px(row_y), x_start: px(0.), width: px(400.) },
                }],
                ..DocumentLayout::default()
            };
            let budget = layout.remaining_page_space_pt(DocPos::at(0, 5), &doc);
            assert_eq!(budget.remaining_height_pt, expected_pt, "case: {name}");
        }
    }
}
