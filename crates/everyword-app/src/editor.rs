//! Custom `everyword` rich-text block element (`RichBlockElement`).
//!
//! Built directly on GPUI's `Element`, `TextSystem::shape_text`, and `EntityInputHandler` so a
//! single paragraph supports mixed **bold**, *italic*, <u>underline</u>, <s>strikethrough</s>,
//! `inline code`, soft word-wrapping, pixel-accurate click/drag selection, and full IME input.

use std::ops::Range;
use std::sync::Arc;

use everyword_core::{Block, BlockKind, FontWeight, StyleDef, TextAlign as CoreAlign};
use parallax::gpui::{
    App, Bounds, Element, ElementId, ElementInputHandler, Entity, FocusHandle, Font, FontStyle,
    FontWeight as GpuiFontWeight, GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels,
    Point, SharedString, Size, StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle,
    Window, WrappedLine, fill, point, px, rgb, size,
};

use crate::EditorShell;

/// Cached visual layout for one block, used for click/drag hit-testing and IME candidate bounds.
#[derive(Clone)]
pub struct BlockLayout {
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    /// Shaped wrapped lines split on hard `\n` breaks, with their starting byte offset in the
    /// block's editable text (excluding prefix).
    pub lines: Vec<ShapedSegment>,
}

#[derive(Clone)]
pub struct ShapedSegment {
    /// Start byte offset inside the block's editable text (0-based).
    pub text_start: usize,
    /// Byte length in the block's editable text.
    pub text_len: usize,
    /// Extra byte offset at the start of `wrapped` occupied by the prefix (only non-zero on line 0).
    pub prefix_offset: usize,
    pub origin_y: Pixels,
    pub wrapped: Arc<WrappedLine>,
}

impl BlockLayout {
    /// Converts a window-space pointer position into a clamped UTF-8 byte offset in the block's
    /// editable text.
    pub fn index_for_position(&self, pos: Point<Pixels>) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let local_x = (pos.x - self.bounds.origin.x).max(px(0.));
        let local_y = pos.y - self.bounds.origin.y;

        // Pick the segment whose vertical span contains `local_y` (or clamp to first/last).
        let seg = self
            .lines
            .iter()
            .find(|s| {
                let h = s.wrapped.size(self.line_height).height;
                local_y < s.origin_y + h
            })
            .unwrap_or_else(|| &self.lines[self.lines.len() - 1]);

        let rel = point(local_x, (local_y - seg.origin_y).max(px(0.)));
        let raw_idx = match seg.wrapped.closest_index_for_position(rel, self.line_height) {
            Ok(i) | Err(i) => i,
        };
        let editable_idx = raw_idx.saturating_sub(seg.prefix_offset).min(seg.text_len);
        seg.text_start + editable_idx
    }

    /// Returns the window-space top-left position of the caret for `editable_offset`.
    pub fn caret_position(&self, editable_offset: usize) -> Point<Pixels> {
        let Some(seg) = self
            .lines
            .iter()
            .find(|s| editable_offset <= s.text_start + s.text_len)
            .or_else(|| self.lines.last())
        else {
            return self.bounds.origin;
        };
        let local_idx = (editable_offset.saturating_sub(seg.text_start)).min(seg.text_len)
            + seg.prefix_offset;
        let rel = seg
            .wrapped
            .position_for_index(local_idx, self.line_height)
            .unwrap_or(point(px(0.), px(0.)));
        point(
            self.bounds.origin.x + rel.x,
            self.bounds.origin.y + seg.origin_y + rel.y,
        )
    }

    /// Returns the caret bounds rectangle for `editable_offset` (used by OS IME candidate windows).
    pub fn caret_bounds(&self, editable_offset: usize) -> Bounds<Pixels> {
        Bounds::new(
            self.caret_position(editable_offset),
            size(px(2.), self.line_height),
        )
    }
}

/// Custom GPUI `Element` that lays out, hit-tests, and paints a rich-text `Block`.
pub struct RichBlockElement {
    pub shell: Entity<EditorShell>,
    pub focus_handle: FocusHandle,
    pub block: Block,
    pub style: StyleDef,
    pub prefix: Option<String>,
    pub is_active: bool,
    pub is_focused: bool,
    pub selection: Range<usize>,
    pub selection_color: Hsla,
    pub caret_color: Hsla,
}

pub struct PrepaintState {
    layout: BlockLayout,
}

impl Element for RichBlockElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::from(format!(
            "rich-block-{}",
            self.block.id.0
        ))))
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
        let font_size = px(self.style.font_size_pt);
        let line_height = px((self.style.font_size_pt * self.style.line_height).max(16.0));
        let block = self.block.clone();
        let style_def = self.style.clone();
        let prefix = self.prefix.clone();

        let mut layout_style = Style::default();
        layout_style.size.width = parallax::gpui::relative(1.).into();

        let layout_id = window.request_measured_layout(
            layout_style,
            move |known_dimensions, available_space, window, _cx| {
                let wrap_width = known_dimensions
                    .width
                    .or(match available_space.width {
                        parallax::gpui::AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(px(480.))
                    .max(px(60.));
                let shaped = shape_block_segments(
                    &block,
                    &style_def,
                    prefix.as_deref(),
                    font_size,
                    line_height,
                    wrap_width,
                    window,
                );
                let total_h = shaped
                    .last()
                    .map(|s| s.origin_y + s.wrapped.size(line_height).height)
                    .unwrap_or(line_height)
                    .max(line_height);
                Size {
                    width: wrap_width,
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
        let font_size = px(self.style.font_size_pt);
        let line_height = px((self.style.font_size_pt * self.style.line_height).max(16.0));
        let wrap_width = bounds.size.width.max(px(60.));
        let lines = shape_block_segments(
            &self.block,
            &self.style,
            self.prefix.as_deref(),
            font_size,
            line_height,
            wrap_width,
            window,
        );
        let layout = BlockLayout {
            bounds,
            line_height,
            lines,
        };

        let block_id = self.block.id;
        let cached = layout.clone();
        self.shell.update(cx, |shell, _| {
            shell.block_layouts.insert(block_id, cached);
        });

        PrepaintState { layout }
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
        if self.is_active {
            window.handle_input(
                &self.focus_handle,
                ElementInputHandler::new(bounds, self.shell.clone()),
                cx,
            );
        }

        let align = map_align(self.style.align);
        let lh = prepaint.layout.line_height;

        // 1. Paint selection highlight quads if this block has a non-empty selection
        if self.is_active && self.selection.start < self.selection.end {
            paint_selection(
                &prepaint.layout,
                &self.selection,
                self.selection_color,
                window,
            );
        }

        // 2. Paint inline backgrounds (e.g., inline code pills) & styled text runs
        for seg in &prepaint.layout.lines {
            let origin = point(bounds.origin.x, bounds.origin.y + seg.origin_y);
            let _ = seg.wrapped.paint_background(origin, lh, align, Some(bounds), window, cx);
            let _ = seg.wrapped.paint(origin, lh, align, Some(bounds), window, cx);
        }

        // 3. Paint crisp 2px caret when focused & selection is collapsed
        if self.is_active && self.is_focused && self.selection.start == self.selection.end {
            let caret_pos = prepaint.layout.caret_position(self.selection.end);
            let caret_bounds = Bounds::new(caret_pos, size(px(2.), lh));
            window.paint_quad(fill(caret_bounds, self.caret_color));
        }
    }
}

fn paint_selection(
    layout: &BlockLayout,
    selection: &Range<usize>,
    color: Hsla,
    window: &mut Window,
) {
    let lh = layout.line_height;
    for seg in &layout.lines {
        let seg_start = seg.text_start;
        let seg_end = seg.text_start + seg.text_len;
        if selection.end <= seg_start || selection.start > seg_end {
            continue;
        }
        let local_start = selection.start.saturating_sub(seg_start).min(seg.text_len) + seg.prefix_offset;
        let local_end = selection.end.saturating_sub(seg_start).min(seg.text_len) + seg.prefix_offset;

        let p_start = seg
            .wrapped
            .position_for_index(local_start, lh)
            .unwrap_or(point(px(0.), px(0.)));
        let p_end = seg
            .wrapped
            .position_for_index(local_end, lh)
            .unwrap_or(point(seg.wrapped.width(), px(0.)));

        let base_x = layout.bounds.origin.x;
        let base_y = layout.bounds.origin.y + seg.origin_y;

        if p_start.y == p_end.y {
            let width = (p_end.x - p_start.x).max(px(4.));
            window.paint_quad(fill(
                Bounds::new(point(base_x + p_start.x, base_y + p_start.y), size(width, lh)),
                color,
            ));
        } else {
            // First visual line: p_start.x -> right edge
            let first_w = (layout.bounds.size.width - p_start.x).max(px(4.));
            window.paint_quad(fill(
                Bounds::new(point(base_x + p_start.x, base_y + p_start.y), size(first_w, lh)),
                color,
            ));
            // Middle visual lines (full width)
            let mut y = p_start.y + lh;
            while y < p_end.y {
                window.paint_quad(fill(
                    Bounds::new(point(base_x, base_y + y), size(layout.bounds.size.width, lh)),
                    color,
                ));
                y += lh;
            }
            // Final visual line: 0 -> p_end.x
            let last_w = p_end.x.max(px(4.));
            window.paint_quad(fill(
                Bounds::new(point(base_x, base_y + p_end.y), size(last_w, lh)),
                color,
            ));
        }
    }
}

fn shape_block_segments(
    block: &Block,
    style: &StyleDef,
    prefix: Option<&str>,
    font_size: Pixels,
    line_height: Pixels,
    wrap_width: Pixels,
    window: &mut Window,
) -> Vec<ShapedSegment> {
    let base_color: Hsla = rgb(style.text_rgb).into();
    let base_weight = map_weight(style.font_weight);
    let base_family = if style.font_family == "Monospace" || matches!(block.kind, BlockKind::Code(_))
    {
        SharedString::from("Monospace")
    } else {
        window.text_style().font().family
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
            // Empty block: render faint placeholder space so caret & height work cleanly.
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

        text_cursor += line_len + 1; // +1 skips the '\n' delimiter
    }

    segments
}

fn append_styled_runs_for_slice(
    doc_runs: &[everyword_core::InlineRun],
    slice: Range<usize>,
    base_family: &SharedString,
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
                SharedString::from("monospace")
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

/// Helper for finding the word boundaries around `offset` on double-click.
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
