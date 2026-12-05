//! Continuous Word-Processor document canvas (`DocumentCanvas`).
//!
//! Renders the entire document body as ONE seamless flowing page of typography (like Apple Pages
//! and Google Docs) — no PowerPoint boxes or per-block selection frames. Supports:
//! - Real resolved system fonts (`FontFamilies::resolve`) with zero missing-font fallbacks
//! - Mixed inline runs (**bold**, *italic*, <u>underline</u>, <s>strikethrough</s>, `inline code`)
//! - Continuous cross-paragraph click, drag-select, double-click word select, and IME input.

use std::ops::Range;
use std::sync::Arc;

use everyword_core::{
    Block, BlockKind, DocPos, Document, FontWeight, StyleDef, StyleId, TextAlign as CoreAlign,
};
use parallax::gpui::{
    App, Bounds, Element, ElementId, ElementInputHandler, Entity, FocusHandle, Font, FontStyle,
    FontWeight as GpuiFontWeight, GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels,
    Point, SharedString, Size, StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle,
    Window, WrappedLine, fill, point, px, rgb, size,
};

use crate::EditorShell;

/// Resolved real system font families discovered from `cx.text_system().all_font_names()`.
#[derive(Debug, Clone)]
pub struct FontFamilies {
    pub sans: SharedString,
    pub mono: SharedString,
}

impl FontFamilies {
    /// Picks the best installed sans-serif and monospace fonts on this host OS.
    pub fn resolve(cx: &App) -> Self {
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
            "SF Mono",
            "Cascadia Code",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
        ];

        let installed = cx.text_system().all_font_names();
        let pick = |candidates: &[&str], fallback: &str| -> SharedString {
            for &name in candidates {
                if installed.iter().any(|f| f == name) {
                    return SharedString::from(name);
                }
            }
            installed
                .first()
                .cloned()
                .map(SharedString::from)
                .unwrap_or_else(|| SharedString::from(fallback))
        };

        Self {
            sans: pick(SANS_CANDIDATES, "Noto Sans"),
            mono: pick(MONO_CANDIDATES, "Noto Sans Mono"),
        }
    }
}

/// Cached continuous layout for every paragraph on the page.
#[derive(Clone, Default)]
pub struct DocumentLayout {
    pub bounds: Bounds<Pixels>,
    pub blocks: Vec<BlockVisual>,
}

#[derive(Clone)]
pub struct BlockVisual {
    pub block_idx: usize,
    pub outer_bounds: Bounds<Pixels>,
    pub text_bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    pub lines: Vec<ShapedSegment>,
}

#[derive(Clone)]
pub struct ShapedSegment {
    pub text_start: usize,
    pub text_len: usize,
    pub prefix_offset: usize,
    pub origin_y: Pixels,
    pub wrapped: Arc<WrappedLine>,
}

impl DocumentLayout {
    /// Hit-tests ANY window-space point on the paper into a continuous [`DocPos`].
    /// Clicking below the last paragraph places the caret at the very end of the document.
    pub fn pos_for_point(&self, pos: Point<Pixels>) -> DocPos {
        if self.blocks.is_empty() {
            return DocPos::default();
        }
        let block = self
            .blocks
            .iter()
            .find(|b| pos.y < b.outer_bounds.origin.y + b.outer_bounds.size.height)
            .unwrap_or_else(|| &self.blocks[self.blocks.len() - 1]);

        if block.lines.is_empty() {
            return DocPos {
                block_idx: block.block_idx,
                offset: 0,
            };
        }

        // Clicking below the last block's text snaps to the end of the document.
        if block.block_idx == self.blocks.len() - 1
            && pos.y > block.text_bounds.origin.y + block.text_bounds.size.height
        {
            let last = &block.lines[block.lines.len() - 1];
            return DocPos {
                block_idx: block.block_idx,
                offset: last.text_start + last.text_len,
            };
        }

        let local_x = (pos.x - block.text_bounds.origin.x).max(px(0.));
        let local_y = pos.y - block.text_bounds.origin.y;
        let seg = block
            .lines
            .iter()
            .find(|s| local_y < s.origin_y + s.wrapped.size(block.line_height).height)
            .unwrap_or_else(|| &block.lines[block.lines.len() - 1]);

        let rel = point(local_x, (local_y - seg.origin_y).max(px(0.)));
        let raw_idx = match seg.wrapped.closest_index_for_position(rel, block.line_height) {
            Ok(i) | Err(i) => i,
        };
        let editable = raw_idx.saturating_sub(seg.prefix_offset).min(seg.text_len);
        DocPos {
            block_idx: block.block_idx,
            offset: seg.text_start + editable,
        }
    }

    /// Returns `(caret_top_left, line_height)` for a continuous [`DocPos`].
    pub fn caret_geometry(&self, pos: DocPos) -> (Point<Pixels>, Pixels) {
        let Some(block) = self.blocks.get(pos.block_idx) else {
            return (self.bounds.origin, px(18.));
        };
        let Some(seg) = block
            .lines
            .iter()
            .find(|s| pos.offset <= s.text_start + s.text_len)
            .or_else(|| block.lines.last())
        else {
            return (block.text_bounds.origin, block.line_height);
        };
        let local_idx =
            (pos.offset.saturating_sub(seg.text_start)).min(seg.text_len) + seg.prefix_offset;
        let rel = seg
            .wrapped
            .position_for_index(local_idx, block.line_height)
            .unwrap_or(point(px(0.), px(0.)));
        (
            point(
                block.text_bounds.origin.x + rel.x,
                block.text_bounds.origin.y + seg.origin_y + rel.y,
            ),
            block.line_height,
        )
    }

    pub fn caret_bounds(&self, pos: DocPos) -> Bounds<Pixels> {
        let (origin, lh) = self.caret_geometry(pos);
        Bounds::new(origin, size(px(2.), lh))
    }
}

/// One continuous GPUI `Element` rendering the entire flowing document on paper.
pub struct DocumentCanvas {
    pub shell: Entity<EditorShell>,
    pub focus_handle: FocusHandle,
    pub document: Document,
    pub fonts: FontFamilies,
    pub is_focused: bool,
    pub sel_start: DocPos,
    pub sel_end: DocPos,
    pub selection_color: Hsla,
    pub caret_color: Hsla,
}

pub struct CanvasPrepaint {
    layout: DocumentLayout,
    styles: Vec<StyleDef>,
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

        let mut layout_style = Style::default();
        layout_style.size.width = parallax::gpui::relative(1.).into();

        let layout_id = window.request_measured_layout(
            layout_style,
            move |known_dimensions, available_space, window, _cx| {
                let width = known_dimensions
                    .width
                    .or(match available_space.width {
                        parallax::gpui::AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(px(500.))
                    .max(px(120.));
                let (layout, _) = build_document_layout(
                    &doc,
                    &fonts,
                    Bounds::new(point(px(0.), px(0.)), size(width, px(640.))),
                    window,
                );
                let content_h = layout
                    .blocks
                    .last()
                    .map(|b| b.outer_bounds.origin.y + b.outer_bounds.size.height)
                    .unwrap_or(px(400.))
                    .max(px(620.));
                Size {
                    width,
                    height: content_h,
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
        let (layout, styles) = build_document_layout(&self.document, &self.fonts, bounds, window);
        let cached = layout.clone();
        self.shell.update(cx, |shell, _| {
            shell.doc_layout = cached;
        });
        CanvasPrepaint { layout, styles }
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
        window.handle_input(
            &self.focus_handle,
            ElementInputHandler::new(bounds, self.shell.clone()),
            cx,
        );

        let has_selection = self.sel_start < self.sel_end;

        for (visual, style) in prepaint.layout.blocks.iter().zip(&prepaint.styles) {
            let block = &self.document.blocks[visual.block_idx];

            // 1. Optional style decoration (only when the style explicitly defines tint/accent/border)
            if let Some(bg) = style.decoration.background_rgb {
                window.paint_quad(fill(visual.outer_bounds, rgb(bg)));
            }
            if let Some(accent) = style.decoration.left_accent_rgb
                && style.decoration.left_accent_pt > 0.0
            {
                let bar = Bounds::new(
                    visual.outer_bounds.origin,
                    size(px(style.decoration.left_accent_pt), visual.outer_bounds.size.height),
                );
                window.paint_quad(fill(bar, rgb(accent)));
            }

            // 2. Continuous cross-paragraph selection highlight
            if has_selection
                && visual.block_idx >= self.sel_start.block_idx
                && visual.block_idx <= self.sel_end.block_idx
            {
                let total_len = block.plain_text().len();
                let s = if visual.block_idx == self.sel_start.block_idx {
                    self.sel_start.offset
                } else {
                    0
                };
                let e = if visual.block_idx == self.sel_end.block_idx {
                    self.sel_end.offset
                } else {
                    total_len
                };
                if s < e || visual.block_idx < self.sel_end.block_idx {
                    paint_block_selection(visual, s..e.max(s), self.selection_color, window);
                }
            }

            // 3. Paint inline backgrounds (e.g. inline code) + styled text runs
            let align = map_align(style.align);
            for seg in &visual.lines {
                let origin = point(
                    visual.text_bounds.origin.x,
                    visual.text_bounds.origin.y + seg.origin_y,
                );
                let _ = seg.wrapped.paint_background(
                    origin,
                    visual.line_height,
                    align,
                    Some(visual.text_bounds),
                    window,
                    cx,
                );
                let _ = seg.wrapped.paint(
                    origin,
                    visual.line_height,
                    align,
                    Some(visual.text_bounds),
                    window,
                    cx,
                );
            }
        }

        // 4. Paint crisp 2px vertical caret when focused & selection is collapsed
        if self.is_focused && self.sel_start == self.sel_end {
            let caret_bounds = prepaint.layout.caret_bounds(self.sel_end);
            window.paint_quad(fill(caret_bounds, self.caret_color));
        }
    }
}

fn build_document_layout(
    doc: &Document,
    fonts: &FontFamilies,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> (DocumentLayout, Vec<StyleDef>) {
    let prefixes = doc.resolved_prefixes();
    let fallback_style = doc
        .styles
        .get(&StyleId::new("body"))
        .cloned()
        .unwrap_or_else(|| StyleDef {
            id: StyleId::new("body"),
            name: "Body".to_string(),
            built_in: true,
            font_family: "System".to_string(),
            font_size_pt: 11.5,
            font_weight: FontWeight::Regular,
            line_height: 1.5,
            space_before_pt: 0.0,
            space_after_pt: 8.0,
            text_rgb: 0x1f2937,
            align: CoreAlign::Left,
            next_style: None,
            numbering: None,
            decoration: Default::default(),
        });

    let mut visuals = Vec::with_capacity(doc.blocks.len());
    let mut styles = Vec::with_capacity(doc.blocks.len());
    let mut cursor_y = bounds.origin.y;

    for (block_idx, (block, prefix)) in doc.blocks.iter().zip(prefixes).enumerate() {
        let style = doc
            .styles
            .get(&block.style)
            .cloned()
            .unwrap_or_else(|| fallback_style.clone());

        if block_idx > 0 {
            cursor_y += px(style.space_before_pt);
        }

        let pad = px(style.decoration.padding_pt);
        let accent_inset = if style.decoration.left_accent_rgb.is_some() {
            px(style.decoration.left_accent_pt + 6.0)
        } else {
            px(0.)
        };
        let font_size = px(style.font_size_pt * 1.15);
        let line_height = px((style.font_size_pt * 1.15 * style.line_height).max(18.0));
        let text_x = bounds.origin.x + pad + accent_inset;
        let text_w = (bounds.size.width - pad * 2.0 - accent_inset).max(px(60.));
        let text_y = cursor_y + pad;

        let lines = shape_block_segments(
            block,
            &style,
            prefix.as_deref(),
            fonts,
            font_size,
            line_height,
            text_w,
            window,
        );

        let text_h = lines
            .last()
            .map(|s| s.origin_y + s.wrapped.size(line_height).height)
            .unwrap_or(line_height)
            .max(line_height);

        let outer_h = text_h + pad * 2.0;
        let outer_bounds = Bounds::new(point(bounds.origin.x, cursor_y), size(bounds.size.width, outer_h));
        let text_bounds = Bounds::new(point(text_x, text_y), size(text_w, text_h));

        visuals.push(BlockVisual {
            block_idx,
            outer_bounds,
            text_bounds,
            line_height,
            lines,
        });
        styles.push(style.clone());
        cursor_y += outer_h + px(style.space_after_pt);
    }

    (
        DocumentLayout {
            bounds,
            blocks: visuals,
        },
        styles,
    )
}

fn paint_block_selection(
    visual: &BlockVisual,
    selection: Range<usize>,
    color: Hsla,
    window: &mut Window,
) {
    let lh = visual.line_height;
    let base_x = visual.text_bounds.origin.x;
    let base_y = visual.text_bounds.origin.y;
    let max_w = visual.text_bounds.size.width;

    for seg in &visual.lines {
        let seg_start = seg.text_start;
        let seg_end = seg.text_start + seg.text_len;
        if selection.end < seg_start || selection.start > seg_end {
            continue;
        }
        let local_s =
            selection.start.saturating_sub(seg_start).min(seg.text_len) + seg.prefix_offset;
        let local_e =
            selection.end.saturating_sub(seg_start).min(seg.text_len) + seg.prefix_offset;

        let p_s = seg
            .wrapped
            .position_for_index(local_s, lh)
            .unwrap_or(point(px(0.), px(0.)));
        let p_e = seg
            .wrapped
            .position_for_index(local_e, lh)
            .unwrap_or(point(seg.wrapped.width(), px(0.)));

        let seg_y = base_y + seg.origin_y;
        if p_s.y == p_e.y {
            let w = (p_e.x - p_s.x).max(px(4.));
            window.paint_quad(fill(Bounds::new(point(base_x + p_s.x, seg_y + p_s.y), size(w, lh)), color));
        } else {
            let first_w = (max_w - p_s.x).max(px(4.));
            window.paint_quad(fill(
                Bounds::new(point(base_x + p_s.x, seg_y + p_s.y), size(first_w, lh)),
                color,
            ));
            let mut y = p_s.y + lh;
            while y < p_e.y {
                window.paint_quad(fill(Bounds::new(point(base_x, seg_y + y), size(max_w, lh)), color));
                y += lh;
            }
            let last_w = p_e.x.max(px(4.));
            window.paint_quad(fill(Bounds::new(point(base_x, seg_y + p_e.y), size(last_w, lh)), color));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_block_segments(
    block: &Block,
    style: &StyleDef,
    prefix: Option<&str>,
    fonts: &FontFamilies,
    font_size: Pixels,
    line_height: Pixels,
    wrap_width: Pixels,
    window: &mut Window,
) -> Vec<ShapedSegment> {
    let base_color: Hsla = rgb(style.text_rgb).into();
    let base_weight = map_weight(style.font_weight);
    let base_family = if style.font_family == "Monospace" || matches!(block.kind, BlockKind::Code(_))
    {
        fonts.mono.clone()
    } else {
        fonts.sans.clone()
    };

    let full_text = block.plain_text();
    let mut segments = Vec::new();
    let mut origin_y = px(0.);
    let mut text_cursor = 0usize;

    let raw_lines: Vec<&str> = if full_text.is_empty() {
        vec![""]
    } else {
        full_text.split('\n').collect()
    };

    for (line_idx, raw_line) in raw_lines.iter().enumerate() {
        let line_len = raw_line.len();
        let line_prefix = if line_idx == 0 {
            prefix.unwrap_or("")
        } else {
            ""
        };
        let prefix_offset = line_prefix.len();

        let mut display = String::with_capacity(prefix_offset + line_len.max(1));
        display.push_str(line_prefix);
        display.push_str(raw_line);

        let mut runs: Vec<TextRun> = Vec::new();
        if prefix_offset > 0 {
            runs.push(TextRun {
                len: prefix_offset,
                font: Font {
                    family: base_family.clone(),
                    weight: GpuiFontWeight::BOLD,
                    style: FontStyle::Normal,
                    ..Default::default()
                },
                color: base_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }

        if line_len > 0 {
            match &block.kind {
                BlockKind::Paragraph { runs: doc_runs } => {
                    append_styled_runs_for_slice(
                        doc_runs,
                        text_cursor..text_cursor + line_len,
                        &base_family,
                        &fonts.mono,
                        base_weight,
                        base_color,
                        &mut runs,
                    );
                }
                _ => {
                    runs.push(TextRun {
                        len: line_len,
                        font: Font {
                            family: base_family.clone(),
                            weight: base_weight,
                            style: FontStyle::Normal,
                            ..Default::default()
                        },
                        color: base_color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
            }
        } else if display.is_empty() {
            display.push(' ');
            runs.push(TextRun {
                len: 1,
                font: Font {
                    family: base_family.clone(),
                    weight: base_weight,
                    style: FontStyle::Normal,
                    ..Default::default()
                },
                color: rgb(0x9ca3af).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }

        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(display),
                font_size,
                &runs,
                Some(wrap_width),
                None,
            )
            .ok()
            .and_then(|mut v| v.pop());

        if let Some(wrapped) = shaped {
            let h = wrapped.size(line_height).height.max(line_height);
            segments.push(ShapedSegment {
                text_start: text_cursor,
                text_len: line_len,
                prefix_offset,
                origin_y,
                wrapped: Arc::new(wrapped),
            });
            origin_y += h;
        } else {
            origin_y += line_height;
        }

        text_cursor += line_len + 1;
    }

    segments
}

#[allow(clippy::too_many_arguments)]
fn append_styled_runs_for_slice(
    doc_runs: &[everyword_core::InlineRun],
    slice: Range<usize>,
    base_family: &SharedString,
    mono_family: &SharedString,
    base_weight: GpuiFontWeight,
    base_color: Hsla,
    out: &mut Vec<TextRun>,
) {
    let mut cursor = 0usize;
    for run in doc_runs {
        let run_end = cursor + run.text.len();
        let overlap_start = slice.start.max(cursor);
        let overlap_end = slice.end.min(run_end);
        if overlap_start < overlap_end {
            let fmt = run.format;
            let family = if fmt.inline_code {
                mono_family.clone()
            } else {
                base_family.clone()
            };
            out.push(TextRun {
                len: overlap_end - overlap_start,
                font: Font {
                    family,
                    weight: if fmt.bold {
                        GpuiFontWeight::BOLD
                    } else {
                        base_weight
                    },
                    style: if fmt.italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    },
                    ..Default::default()
                },
                color: base_color,
                background_color: fmt.inline_code.then(|| rgb(0xe5e7eb).into()),
                underline: fmt.underline.then(|| UnderlineStyle {
                    color: Some(base_color),
                    thickness: px(1.),
                    wavy: false,
                }),
                strikethrough: fmt.strikethrough.then(|| StrikethroughStyle {
                    color: Some(base_color),
                    thickness: px(1.),
                }),
            });
        }
        cursor = run_end;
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
