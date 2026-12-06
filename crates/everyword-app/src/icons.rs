//! Pure declarative vector icon glyphs stroked on a 24×24 grid via GPUI `PathBuilder`.
//!
//! Every toolbar and inspector icon is defined as normalized polyline stroke segments in [`ICON_PATHS`]
//! so icons render crisp at any DPI across Linux, macOS, Windows, and Web with zero external font/SVG
//! asset dependencies.

use parallax::gpui::{Bounds, Hsla, IntoElement, PathBuilder, Pixels, canvas, point, px};
use parallax::prelude::Styled as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconGlyph {
    Sidebar,
    Plus,
    SectionAdd,
    Comment,
    Image,
    PageBreak,
    Table,
    Chart,
    TextBox,
    Code,
    Divider,
    Share,
    Brush,
    DocumentPage,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    Outdent,
    Indent,
    Gear,
    Undo,
    Redo,
    ChevronDown,
}

type Polyline = &'static [(f32, f32)];

// Declarative 24×24 stroke table: each icon is a slice of polylines in 0..=24 coordinates.
fn polylines(glyph: IconGlyph) -> &'static [Polyline] {
    match glyph {
        IconGlyph::Sidebar => &[
            &[(3., 5.), (21., 5.), (21., 19.), (3., 19.), (3., 5.)],
            &[(9., 5.), (9., 19.)],
            &[(5.5, 8.5), (7., 8.5)],
            &[(5.5, 11.5), (7., 11.5)],
        ],
        IconGlyph::Plus => &[
            &[(4., 4.), (20., 4.), (20., 20.), (4., 20.), (4., 4.)],
            &[(12., 8.), (12., 16.)],
            &[(8., 12.), (16., 12.)],
        ],
        IconGlyph::SectionAdd => &[
            &[(4., 7.), (14., 7.)],
            &[(4., 12.), (14., 12.)],
            &[(4., 17.), (11., 17.)],
            &[(18., 13.), (18., 19.)],
            &[(15., 16.), (21., 16.)],
        ],
        IconGlyph::Comment => &[&[
            (4., 6.),
            (20., 6.),
            (20., 16.),
            (11., 16.),
            (7., 20.),
            (7., 16.),
            (4., 16.),
            (4., 6.),
        ]],
        IconGlyph::Image => &[
            &[(3., 5.), (21., 5.), (21., 19.), (3., 19.), (3., 5.)],
            &[(3., 16.), (8.5, 11.), (13., 15.), (16.5, 12.), (21., 16.5)],
            &[(7.5, 8.5), (9., 8.5), (9., 10.), (7.5, 10.), (7.5, 8.5)],
        ],
        IconGlyph::PageBreak => &[
            &[(6., 3.), (18., 3.), (18., 9.), (6., 9.), (6., 3.)],
            &[(3., 12.), (8., 12.)],
            &[(10.5, 12.), (13.5, 12.)],
            &[(16., 12.), (21., 12.)],
            &[(6., 15.), (18., 15.), (18., 21.), (6., 21.), (6., 15.)],
        ],
        IconGlyph::Table => &[
            &[(3., 5.), (21., 5.), (21., 19.), (3., 19.), (3., 5.)],
            &[(3., 10.), (21., 10.)],
            &[(3., 14.5), (21., 14.5)],
            &[(9., 5.), (9., 19.)],
            &[(15., 5.), (15., 19.)],
        ],
        IconGlyph::Chart => &[
            &[(12., 3.), (20., 7.), (21., 14.), (16., 20.), (8., 20.), (3., 14.), (4., 7.), (12., 3.)],
            &[(12., 3.), (12., 12.), (19.5, 12.)],
        ],
        IconGlyph::TextBox => &[
            &[(4., 5.), (20., 5.), (20., 19.), (4., 19.), (4., 5.)],
            &[(9., 16.), (12., 8.), (15., 16.)],
            &[(10.2, 13.5), (13.8, 13.5)],
        ],
        IconGlyph::Code => &[
            &[(8.5, 8.), (4., 12.), (8.5, 16.)],
            &[(15.5, 8.), (20., 12.), (15.5, 16.)],
            &[(13.5, 6.5), (10.5, 17.5)],
        ],
        IconGlyph::Divider => &[
            &[(3., 12.), (21., 12.)],
            &[(7., 7.), (17., 7.)],
            &[(7., 17.), (17., 17.)],
        ],
        IconGlyph::Share => &[
            &[(12., 15.), (12., 4.)],
            &[(8., 8.), (12., 4.), (16., 8.)],
            &[(5., 13.), (5., 20.), (19., 20.), (19., 13.)],
        ],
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
        IconGlyph::Gear => &[
            &[(12., 8.5), (15., 10.), (15., 14.), (12., 15.5), (9., 14.), (9., 10.), (12., 8.5)],
            &[(12., 5.), (12., 7.5)],
            &[(12., 16.5), (12., 19.)],
            &[(5., 12.), (7.5, 12.)],
            &[(16.5, 12.), (19., 12.)],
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
            let sx = bounds.size.width / 24.0;
            let sy = bounds.size.height / 24.0;
            let stroke = px(1.55);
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
