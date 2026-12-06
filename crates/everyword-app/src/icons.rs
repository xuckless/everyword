//! Crisp 24×24 stroked vector icon system + Law #18 icon crossfade helper.
//!
//! Every icon is defined declaratively as normalized polyline stroke segments in `0..=24` coordinates
//! and painted on whole device pixels via GPUI `PathBuilder`, so icons stay razor-sharp at every scale.

use std::time::Duration;

use parallax::gpui::{
    AnyElement, App, Bounds, Hsla, IntoElement, PathBuilder, Pixels, SharedString, Window, canvas,
    div, point, prelude::*, px,
};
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

type Polyline = &'static [(f32, f32)];

// Declarative 24×24 stroke table: each icon is a slice of polylines in 0..=24 coordinates.
fn polylines(glyph: IconGlyph) -> &'static [Polyline] {
    match glyph {
        IconGlyph::Sidebar => &[
            &[(3.5, 5.), (20.5, 5.), (20.5, 19.), (3.5, 19.), (3.5, 5.)],
            &[(9.5, 5.), (9.5, 19.)],
        ],
        IconGlyph::Plus => &[&[(12., 5.5), (12., 18.5)], &[(5.5, 12.), (18.5, 12.)]],
        IconGlyph::SectionAdd => &[
            &[(4., 7.), (14., 7.)],
            &[(4., 12.), (14., 12.)],
            &[(4., 17.), (10.5, 17.)],
            &[(18., 13.), (18., 19.)],
            &[(15., 16.), (21., 16.)],
        ],
        IconGlyph::Comment => &[&[
            (4., 5.5),
            (20., 5.5),
            (20., 16.),
            (11.5, 16.),
            (7., 19.5),
            (7., 16.),
            (4., 16.),
            (4., 5.5),
        ]],
        IconGlyph::Image => &[
            &[(3.5, 5.), (20.5, 5.), (20.5, 19.), (3.5, 19.), (3.5, 5.)],
            &[(3.5, 16.), (8.5, 11.), (13., 15.), (16.5, 12.), (20.5, 16.)],
            &[(7.5, 8.5), (9., 8.5), (9., 10.), (7.5, 10.), (7.5, 8.5)],
        ],
        IconGlyph::PageBreak => &[
            &[(6., 3.5), (18., 3.5), (18., 9.), (6., 9.), (6., 3.5)],
            &[(3.5, 12.), (8., 12.)],
            &[(10.5, 12.), (13.5, 12.)],
            &[(16., 12.), (20.5, 12.)],
            &[(6., 15.), (18., 15.), (18., 20.5), (6., 20.5), (6., 15.)],
        ],
        IconGlyph::Table => &[
            &[(3.5, 5.), (20.5, 5.), (20.5, 19.), (3.5, 19.), (3.5, 5.)],
            &[(3.5, 10.), (20.5, 10.)],
            &[(3.5, 14.5), (20.5, 14.5)],
            &[(9.5, 5.), (9.5, 19.)],
            &[(15., 5.), (15., 19.)],
        ],
        IconGlyph::Quote => &[
            &[(5.5, 7.), (5.5, 17.)],
            &[(10., 8.5), (19., 8.5)],
            &[(10., 12.5), (18., 12.5)],
            &[(10., 16.5), (15.5, 16.5)],
        ],
        IconGlyph::Heading => &[
            &[(6., 6.), (6., 18.)],
            &[(18., 6.), (18., 18.)],
            &[(6., 12.), (18., 12.)],
        ],
        IconGlyph::Code => &[
            &[(8.5, 8.), (4.5, 12.), (8.5, 16.)],
            &[(15.5, 8.), (19.5, 12.), (15.5, 16.)],
            &[(13.5, 6.5), (10.5, 17.5)],
        ],
        IconGlyph::Divider => &[
            &[(3.5, 12.), (20.5, 12.)],
            &[(7.5, 7.5), (16.5, 7.5)],
            &[(7.5, 16.5), (16.5, 16.5)],
        ],
        IconGlyph::SaveArrow => &[
            &[(12., 15.), (12., 4.5)],
            &[(8., 8.5), (12., 4.5), (16., 8.5)],
            &[(5., 14.), (5., 19.5), (19., 19.5), (19., 14.)],
        ],
        IconGlyph::Check => &[&[(5.5, 12.5), (10., 17.), (18.5, 7.5)]],
        IconGlyph::Close => &[&[(6.5, 6.5), (17.5, 17.5)], &[(17.5, 6.5), (6.5, 17.5)]],
        IconGlyph::Minus => &[&[(6., 12.), (18., 12.)]],
        IconGlyph::Brush => &[
            &[(18.5, 4.), (20.5, 6.), (11.5, 15.), (9.5, 13.), (18.5, 4.)],
            &[(9.5, 13.), (6., 15.), (5., 19.), (9., 18.), (11.5, 15.)],
        ],
        IconGlyph::DocumentPage => &[
            &[(6., 3.5), (14.5, 3.5), (18.5, 7.5), (18.5, 20.5), (6., 20.5), (6., 3.5)],
            &[(14., 3.5), (14., 8.), (18.5, 8.)],
            &[(9., 12.), (15.5, 12.)],
            &[(9., 15.5), (15.5, 15.5)],
        ],
        IconGlyph::AlignLeft => &[
            &[(4., 6.), (20., 6.)],
            &[(4., 10.), (15., 10.)],
            &[(4., 14.), (20., 14.)],
            &[(4., 18.), (13., 18.)],
        ],
        IconGlyph::AlignCenter => &[
            &[(4., 6.), (20., 6.)],
            &[(7., 10.), (17., 10.)],
            &[(4., 14.), (20., 14.)],
            &[(8., 18.), (16., 18.)],
        ],
        IconGlyph::AlignRight => &[
            &[(4., 6.), (20., 6.)],
            &[(9., 10.), (20., 10.)],
            &[(4., 14.), (20., 14.)],
            &[(11., 18.), (20., 18.)],
        ],
        IconGlyph::AlignJustify => &[
            &[(4., 6.), (20., 6.)],
            &[(4., 10.), (20., 10.)],
            &[(4., 14.), (20., 14.)],
            &[(4., 18.), (20., 18.)],
        ],
        IconGlyph::Outdent => &[
            &[(4., 6.), (20., 6.)],
            &[(11., 10.), (20., 10.)],
            &[(11., 14.), (20., 14.)],
            &[(4., 18.), (20., 18.)],
            &[(8., 9.5), (4.5, 12.), (8., 14.5)],
        ],
        IconGlyph::Indent => &[
            &[(4., 6.), (20., 6.)],
            &[(11., 10.), (20., 10.)],
            &[(11., 14.), (20., 14.)],
            &[(4., 18.), (20., 18.)],
            &[(4.5, 9.5), (8., 12.), (4.5, 14.5)],
        ],
        IconGlyph::Sliders => &[
            &[(4., 7.5), (20., 7.5)],
            &[(9., 5.5), (9., 9.5)],
            &[(4., 16.5), (20., 16.5)],
            &[(15., 14.5), (15., 18.5)],
        ],
        IconGlyph::Undo => &[
            &[(9., 7.), (4.5, 11.), (9., 15.)],
            &[(5., 11.), (15., 11.), (19., 13.), (19., 17.), (15., 18.5)],
        ],
        IconGlyph::Redo => &[
            &[(15., 7.), (19.5, 11.), (15., 15.)],
            &[(19., 11.), (9., 11.), (5., 13.), (5., 17.), (9., 18.5)],
        ],
        IconGlyph::ChevronDown => &[&[(7., 9.5), (12., 14.5), (17., 9.5)]],
    }
}

/// Renders a crisp stroked 24×24 vector icon at `size_px` in `color`.
pub fn vector_icon(glyph: IconGlyph, size_px: f32, color: Hsla) -> impl IntoElement {
    let lines = polylines(glyph);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            if size_px <= 0.5 || color.a <= 0.01 {
                return;
            }
            let sx = bounds.size.width / 24.0;
            let sy = bounds.size.height / 24.0;
            let stroke = px((1.65 * (size_px / 16.0)).clamp(1.2, 2.0));
            for line in lines {
                let mut builder = PathBuilder::stroke(stroke);
                for (idx, &(gx, gy)) in line.iter().enumerate() {
                    let pt = point(bounds.origin.x + sx * gx, bounds.origin.y + sy * gy);
                    if idx == 0 {
                        builder.move_to(pt);
                    } else {
                        builder.line_to(pt);
                    }
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .w(px(size_px))
    .h(px(size_px))
    .flex_shrink_0()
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
