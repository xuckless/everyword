//! The app's icons by role (`ui.tsx`'s icon set, plus the roles the design does not draw), each a
//! Lucide icon from Parallax, drawn by one rule: `design.icon`'s 16px at a 1.6 stroke, in the text
//! colour the widget around it sets (ink-2 at rest, ink on hover or when on, ink-3 disabled).

use parallax::icons::{Icon, icon};
use parallax::gpui::px;

use crate::theme::Grid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconGlyph {
    Sidebar,
    Text,
    Table,
    Figure,
    Code,
    Callout,
    Rule,
    PageBreak,
    Undo,
    Redo,
    Export,
    Format,
    Doc,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    Outdent,
    Indent,
    Plus,
    Minus,
    Close,
    Check,
    Chevron,
    Fit,
    Previous,
    Next,
    /// The compact bar's single overflow dropdown.
    More,
    Checklist,
    Math,
    Copy,
    Toc,
}

impl IconGlyph {
    /// The Lucide drawing for each role: swap a drawing here.
    const fn lucide(self) -> &'static str {
        match self {
            Self::Sidebar => "panel-left",
            Self::Text => "type",
            Self::Table => "table",
            Self::Figure => "image",
            Self::Code => "code",
            Self::Callout => "message-square",
            Self::Rule => "separator-horizontal",
            Self::PageBreak => "between-horizontal-start",
            Self::Undo => "undo-2",
            Self::Redo => "redo-2",
            Self::Export => "share",
            Self::Format => "pencil",
            Self::Doc => "file-text",
            Self::AlignLeft => "text-align-start",
            Self::AlignCenter => "text-align-center",
            Self::AlignRight => "text-align-end",
            Self::AlignJustify => "text-align-justify",
            Self::Outdent => "indent-decrease",
            Self::Indent => "indent-increase",
            Self::Plus => "plus",
            Self::Minus => "minus",
            Self::Close => "x",
            Self::Check => "check",
            Self::Chevron => "chevron-down",
            Self::Fit => "scan",
            Self::Previous => "arrow-up",
            Self::Next => "arrow-down",
            Self::More => "ellipsis",
            Self::Checklist => "list-checks",
            Self::Math => "sigma",
            Self::Copy => "copy",
            Self::Toc => "list-tree",
        }
    }
}

/// `glyph` by the design's icon rule, in the colour of the text around it.
pub fn glyph(glyph: IconGlyph) -> Icon {
    icon(glyph.lucide()).size(px(Grid::ICON)).stroke(Grid::ICON_STROKE)
}
