//! The app's icons, by role, drawn from Parallax's Lucide set, plus the Law #18 icon crossfade.

use std::time::Duration;

use parallax::gpui::{AnyElement, App, Hsla, IntoElement, SharedString, Window, div, prelude::*, px};
use parallax::icons::icon;
use parallax::motion::{ImplicitExt as _, Timing};

use crate::motion::{EASE_OUT, ICON_SWAP_MS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconGlyph {
    Sidebar,
    Plus,
    SectionAdd,
    Comment,
    Image,
    PageBreak,
    Table,
    Quote,
    Heading,
    Code,
    Divider,
    SaveArrow,
    Check,
    Close,
    Minus,
    Brush,
    DocumentPage,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    Outdent,
    Indent,
    Sliders,
    Undo,
    Redo,
    ChevronDown,
}

impl IconGlyph {
    /// The Lucide icon (`parallax::icons`) drawn for each glyph: the app names icons by role,
    /// this table picks the drawing. Swap a drawing here, or override it on the theme's icon set.
    fn lucide(self) -> &'static str {
        match self {
            Self::Sidebar => "panel-left",
            Self::Plus => "plus",
            Self::SectionAdd => "list-plus",
            Self::Comment => "message-square",
            Self::Image => "image",
            Self::PageBreak => "between-horizontal-start",
            Self::Table => "table",
            Self::Quote => "text-quote",
            Self::Heading => "heading",
            Self::Code => "code",
            Self::Divider => "separator-horizontal",
            Self::SaveArrow => "upload",
            Self::Check => "check",
            Self::Close => "x",
            Self::Minus => "minus",
            Self::Brush => "paintbrush",
            Self::DocumentPage => "file-text",
            Self::AlignLeft => "text-align-start",
            Self::AlignCenter => "text-align-center",
            Self::AlignRight => "text-align-end",
            Self::AlignJustify => "text-align-justify",
            Self::Outdent => "indent-decrease",
            Self::Indent => "indent-increase",
            Self::Sliders => "sliders-horizontal",
            Self::Undo => "undo-2",
            Self::Redo => "redo-2",
            Self::ChevronDown => "chevron-down",
        }
    }
}

/// Renders `glyph` at `size_px` in `color`, on whole device pixels.
pub fn vector_icon(glyph: IconGlyph, size_px: f32, color: Hsla) -> impl IntoElement {
    icon(glyph.lucide()).size(px(size_px)).color(color)
}

/// Law #18: Crossfades two icons (`primary` ↔ `alt`) with simultaneous opacity, micro-scale (`0.55 ↔ 1.0`),
/// and soft halo/defocus softening (`CreatorStudio` `.btn-ic > .swap` pattern).
pub fn crossfade_icon(
    key: &'static str,
    show_alt: bool,
    primary: (IconGlyph, Hsla),
    alt: (IconGlyph, Hsla),
    size_px: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = window.animated(
        SharedString::from(key),
        if show_alt { 1.0_f32 } else { 0.0_f32 },
        Timing::new(Duration::from_millis(ICON_SWAP_MS), EASE_OUT),
        cx,
    );
    let a_opacity = (1.0 - t).clamp(0.0, 1.0);
    let b_opacity = t.clamp(0.0, 1.0);
    let a_size = size_px * (0.55 + 0.45 * a_opacity);
    let b_size = size_px * (0.55 + 0.45 * b_opacity);
    // Mid-transition defocus halo (`4 * t * (1 - t)` peaks at 0.5, zero at rest).
    let soft_blur = 4.0 * t * (1.0 - t);

    div()
        .relative()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .when(soft_blur > 0.05, |el| {
            let glow_c = if t < 0.5 { primary.1 } else { alt.1 };
            el.child(
                div()
                    .absolute()
                    .w(px(size_px * 0.75))
                    .h(px(size_px * 0.75))
                    .rounded_full()
                    .bg(glow_c.opacity(soft_blur * 0.22)),
            )
        })
        .when(a_opacity > 0.02, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(vector_icon(
                        primary.0,
                        a_size,
                        primary.1.opacity(a_opacity * primary.1.a),
                    )),
            )
        })
        .when(b_opacity > 0.02, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(vector_icon(
                        alt.0,
                        b_size,
                        alt.1.opacity(b_opacity * alt.1.a),
                    )),
            )
        })
        .into_any_element()
}
