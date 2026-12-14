//! Declarative, strictly-typed style definitions and style sets.
//!
//! Preset and user-created styles share the exact same data shape: typography, spacing,
//! list/numbering rules, block decorations, and next-block flow rules (e.g., Enter after
//! `Question` transitions to `Answer`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// Stable identifier for a style inside a [`StyleSet`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StyleId(pub String);

impl StyleId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontWeight {
    #[default]
    Regular,
    Medium,
    SemiBold,
    Bold,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl TextAlign {
    pub fn css(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberingFormat {
    Decimal,
    UpperAlpha,
    LowerAlpha,
    UpperRoman,
}

/// Paragraph list / bullet presentation mode (shown in Inspector → Bullets & Lists).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListKind {
    #[default]
    None,
    Bullet,
    Dash,
    Decimal,
    LowerAlpha,
    /// Uses the style's [`AutoNumbering`] rule (`Q1.`, `Step 1:`, etc.).
    CustomStyle,
}

impl ListKind {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::None, "None"),
        (Self::Bullet, "Bullet"),
        (Self::Dash, "Dash"),
        (Self::Decimal, "1. 2. 3."),
        (Self::LowerAlpha, "a. b. c."),
        (Self::CustomStyle, "From style"),
    ];

    /// Whether this kind draws its own bullet or counter marker (as opposed to none or a style rule).
    pub fn has_marker(self) -> bool {
        self.format_marker(1).is_some()
    }

    pub fn format_marker(self, index: u32) -> Option<String> {
        match self {
            Self::None | Self::CustomStyle => None,
            Self::Bullet => Some("•  ".to_string()),
            Self::Dash => Some("–  ".to_string()),
            Self::Decimal => Some(format!("{index}.  ")),
            Self::LowerAlpha => Some(format!("{})  ", alpha_token(index, b'a'))),
        }
    }
}

/// Built-in inline character styles matching Apple Pages' Character Styles dropdown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CharacterStyle {
    #[default]
    None,
    Emphasis,
    Strong,
    Code,
    Accent,
}

impl CharacterStyle {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::None, "None"),
        (Self::Emphasis, "Emphasis"),
        (Self::Strong, "Strong"),
        (Self::Code, "Code"),
        (Self::Accent, "Accent"),
    ];
}

/// Declarative auto-numbering rule attached to a style (e.g., `Q1.`, `Step 1:`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoNumbering {
    /// Counter bucket name; styles sharing a counter increment the same sequence.
    pub counter: String,
    pub prefix: String,
    pub suffix: String,
    pub format: NumberingFormat,
    /// Optional style whose appearance resets this counter back to 0 (e.g., `heading-1`).
    #[serde(default)]
    pub reset_on: Option<StyleId>,
}

impl AutoNumbering {
    /// Formats a 1-based counter value according to this rule.
    pub fn format_label(&self, index: u32) -> String {
        let token = match self.format {
            NumberingFormat::Decimal => index.to_string(),
            NumberingFormat::UpperAlpha => alpha_token(index, b'A'),
            NumberingFormat::LowerAlpha => alpha_token(index, b'a'),
            NumberingFormat::UpperRoman => roman_token(index),
        };
        format!("{}{}{}", self.prefix, token, self.suffix)
    }
}

/// Spreadsheet-style alpha tokens: `a`..`z`, then `aa`, `ab`, ... (Word's convention), so a list
/// past item 26 does not repeat item 1's marker.
pub(crate) fn alpha_token(mut index: u32, base: u8) -> String {
    if index == 0 {
        return "0".to_string();
    }
    let mut letters = Vec::new();
    while index > 0 {
        index -= 1;
        letters.push((base + (index % 26) as u8) as char);
        index /= 26;
    }
    letters.iter().rev().collect()
}

fn roman_token(mut value: u32) -> String {
    if value == 0 {
        return "0".to_string();
    }
    // Ordered largest-to-smallest; every Roman numeral is built from this table.
    const TABLE: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(n, sym) in TABLE {
        while value >= n {
            out.push_str(sym);
            value -= n;
        }
    }
    out
}

/// Optional visual container styling for a block (callout tints, accent bars, borders).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BlockDecoration {
    /// Optional 0xRRGGBB background fill.
    pub background_rgb: Option<u32>,
    /// Optional 0xRRGGBB left accent bar and width in points.
    pub left_accent_rgb: Option<u32>,
    pub left_accent_pt: f32,
    /// Optional 0xRRGGBB full border and width in points.
    pub border_rgb: Option<u32>,
    pub border_pt: f32,
    pub padding_pt: f32,
}

/// Complete declarative specification of a paragraph or block style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleDef {
    pub id: StyleId,
    pub name: String,
    pub built_in: bool,
    pub font_family: String,
    pub font_size_pt: f32,
    pub font_weight: FontWeight,
    #[serde(default)]
    pub italic: bool,
    pub line_height: f32,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub text_rgb: u32,
    pub align: TextAlign,
    #[serde(default)]
    pub indent_pt: f32,
    #[serde(default)]
    pub list_kind: ListKind,
    #[serde(default)]
    pub drop_cap: bool,
    /// Pagination never strands this block at a page bottom away from the block after it.
    #[serde(default)]
    pub keep_with_next: bool,
    /// Style automatically applied to the next block created when pressing Enter.
    /// `None` keeps the same style.
    pub next_style: Option<StyleId>,
    /// Outline depth for heading styles (1 = Heading 1): drives the Navigator outline and
    /// table-of-contents entries. `None` means the style never appears in either. Custom
    /// styles cloned from a heading inherit it.
    #[serde(default)]
    pub outline_level: Option<u8>,
    pub numbering: Option<AutoNumbering>,
    pub decoration: BlockDecoration,
}

impl StyleDef {
    /// The built-in Body style: the fallback for any block whose style is missing.
    pub fn body() -> Self {
        BODY_PRESET.to_def()
    }
}

/// Named collection of styles that can be shared across documents as a Style Set or Template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleSet {
    pub name: String,
    styles: BTreeMap<StyleId, StyleDef>,
}

/// Compact row for declarative built-in style tables.
struct PresetRow {
    id: &'static str,
    name: &'static str,
    font_family: &'static str,
    font_size_pt: f32,
    font_weight: FontWeight,
    italic: bool,
    line_height: f32,
    space_before_pt: f32,
    space_after_pt: f32,
    indent_pt: f32,
    text_rgb: u32,
    align: TextAlign,
    keep_with_next: bool,
    next_style: Option<&'static str>,
    decoration: BlockDecoration,
}

const NO_DECORATION: BlockDecoration = BlockDecoration {
    background_rgb: None,
    left_accent_rgb: None,
    left_accent_pt: 0.0,
    border_rgb: None,
    border_pt: 0.0,
    padding_pt: 0.0,
};

impl PresetRow {
    fn to_def(&self) -> StyleDef {
        StyleDef {
            id: StyleId::new(self.id),
            name: self.name.to_string(),
            built_in: true,
            font_family: self.font_family.to_string(),
            font_size_pt: self.font_size_pt,
            font_weight: self.font_weight,
            italic: self.italic,
            line_height: self.line_height,
            space_before_pt: self.space_before_pt,
            space_after_pt: self.space_after_pt,
            text_rgb: self.text_rgb,
            align: self.align,
            indent_pt: self.indent_pt,
            list_kind: ListKind::None,
            drop_cap: false,
            keep_with_next: self.keep_with_next,
            next_style: self.next_style.map(StyleId::new),
            outline_level: match self.id {
                "heading-1" => Some(1),
                "heading-2" => Some(2),
                "heading-3" => Some(3),
                _ => None,
            },
            numbering: None,
            decoration: self.decoration.clone(),
        }
    }
}

/// Body is the style every orphaned block falls back to, so it is named on its own.
const BODY_PRESET: PresetRow = PresetRow {
    id: "body",
    name: "Body",
    font_family: "Serif",
    font_size_pt: 12.5,
    font_weight: FontWeight::Regular,
    italic: false,
    line_height: 1.5,
    space_before_pt: 0.0,
    space_after_pt: 8.0,
    indent_pt: 0.0,
    text_rgb: 0x111827,
    align: TextAlign::Justify,
    keep_with_next: false,
    next_style: None,
    decoration: NO_DECORATION,
};

// Every default preset style is one row here; add a row to add a preset.
const DEFAULT_PRESETS: &[PresetRow] = &[
    PresetRow {
        id: "title",
        name: "Title",
        font_family: "Serif",
        font_size_pt: 26.0,
        font_weight: FontWeight::Bold,
        italic: false,
        line_height: 1.2,
        space_before_pt: 0.0,
        space_after_pt: 12.0,
        indent_pt: 0.0,
        text_rgb: 0x111827,
        align: TextAlign::Left,
        keep_with_next: true,
        next_style: Some("body"),
        decoration: NO_DECORATION,
    },
    PresetRow {
        id: "heading-1",
        name: "Heading 1",
        font_family: "Serif",
        font_size_pt: 20.0,
        font_weight: FontWeight::Bold,
        italic: false,
        line_height: 1.25,
        space_before_pt: 16.0,
        space_after_pt: 6.0,
        indent_pt: 0.0,
        text_rgb: 0x111827,
        align: TextAlign::Left,
        keep_with_next: true,
        next_style: Some("body"),
        decoration: NO_DECORATION,
    },
    PresetRow {
        id: "heading-2",
        name: "Heading 2",
        font_family: "Serif",
        font_size_pt: 15.5,
        font_weight: FontWeight::Bold,
        italic: false,
        line_height: 1.3,
        space_before_pt: 12.0,
        space_after_pt: 4.0,
        indent_pt: 0.0,
        text_rgb: 0x111827,
        align: TextAlign::Left,
        keep_with_next: true,
        next_style: Some("body"),
        decoration: NO_DECORATION,
    },
    PresetRow {
        id: "heading-3",
        name: "Heading 3",
        font_family: "Serif",
        font_size_pt: 13.5,
        font_weight: FontWeight::SemiBold,
        italic: false,
        line_height: 1.35,
        space_before_pt: 8.0,
        space_after_pt: 3.0,
        indent_pt: 0.0,
        text_rgb: 0x1f2937,
        align: TextAlign::Left,
        keep_with_next: true,
        next_style: Some("body"),
        decoration: NO_DECORATION,
    },
    BODY_PRESET,
    PresetRow {
        id: "quote",
        name: "Quote",
        font_family: "Serif",
        font_size_pt: 12.0,
        font_weight: FontWeight::Regular,
        italic: true,
        line_height: 1.5,
        space_before_pt: 4.0,
        space_after_pt: 8.0,
        indent_pt: 18.0,
        text_rgb: 0x374151,
        align: TextAlign::Justify,
        keep_with_next: false,
        next_style: Some("body"),
        decoration: BlockDecoration {
            left_accent_rgb: Some(0x8b6cff),
            left_accent_pt: 2.5,
            padding_pt: 6.0,
            ..NO_DECORATION
        },
    },
    PresetRow {
        id: "code",
        name: "Code",
        font_family: "Monospace",
        font_size_pt: 10.5,
        font_weight: FontWeight::Regular,
        italic: false,
        line_height: 1.45,
        space_before_pt: 6.0,
        space_after_pt: 10.0,
        indent_pt: 0.0,
        text_rgb: 0x111827,
        align: TextAlign::Left,
        keep_with_next: false,
        next_style: Some("body"),
        decoration: BlockDecoration {
            background_rgb: Some(0xf3f3ef),
            padding_pt: 8.0,
            ..NO_DECORATION
        },
    },
];

impl StyleSet {
    /// Standard Apple Pages-inspired preset style set.
    pub fn default_presets() -> Self {
        Self {
            name: "Default".to_string(),
            styles: DEFAULT_PRESETS
                .iter()
                .map(|row| (StyleId::new(row.id), row.to_def()))
                .collect(),
        }
    }

    /// Custom Style Set for Q&A assignments: Enter after `Question` flows into `Answer`,
    /// and `Question` auto-numbers seamlessly as `Q1.`, `Q2.` without boxy PowerPoint frames.
    pub fn assignment_qa_preset() -> Self {
        let mut set = Self::default_presets();
        set.name = "Assignment Q&A".to_string();

        set.upsert(StyleDef {
            id: StyleId::new("question"),
            name: "Question".to_string(),
            built_in: false,
            font_family: "Serif".to_string(),
            font_size_pt: 13.0,
            font_weight: FontWeight::Bold,
            italic: false,
            line_height: 1.4,
            space_before_pt: 12.0,
            space_after_pt: 4.0,
            text_rgb: 0x111827,
            align: TextAlign::Left,
            indent_pt: 0.0,
            list_kind: ListKind::CustomStyle,
            drop_cap: false,
            keep_with_next: true,
            next_style: Some(StyleId::new("answer")),
            numbering: Some(AutoNumbering {
                counter: "question".to_string(),
                prefix: "Q".to_string(),
                suffix: ". ".to_string(),
                format: NumberingFormat::Decimal,
                reset_on: Some(StyleId::new("heading-1")),
            }),
            outline_level: None,
            decoration: BlockDecoration::default(),
        });

        set.upsert(StyleDef {
            id: StyleId::new("answer"),
            name: "Answer".to_string(),
            built_in: false,
            font_family: "Serif".to_string(),
            font_size_pt: 12.5,
            font_weight: FontWeight::Regular,
            italic: false,
            line_height: 1.55,
            space_before_pt: 2.0,
            space_after_pt: 10.0,
            text_rgb: 0x111827,
            align: TextAlign::Justify,
            indent_pt: 0.0,
            list_kind: ListKind::None,
            drop_cap: false,
            keep_with_next: false,
            next_style: Some(StyleId::new("question")),
            numbering: None,
            outline_level: None,
            decoration: BlockDecoration::default(),
        });

        set
    }

    /// Style Set for Technical Specs: `Step` auto-numbers (`Step 1:`) and resets under `Heading 1`,
    /// plus a highlighted `Callout` style.
    pub fn technical_spec_preset() -> Self {
        let mut set = Self::default_presets();
        set.name = "Technical Spec".to_string();

        set.upsert(StyleDef {
            id: StyleId::new("step"),
            name: "Step".to_string(),
            built_in: false,
            font_family: "Sans".to_string(),
            font_size_pt: 12.0,
            font_weight: FontWeight::SemiBold,
            italic: false,
            line_height: 1.45,
            space_before_pt: 8.0,
            space_after_pt: 4.0,
            text_rgb: 0x111827,
            align: TextAlign::Left,
            indent_pt: 0.0,
            list_kind: ListKind::CustomStyle,
            drop_cap: false,
            keep_with_next: false,
            next_style: Some(StyleId::new("body")),
            numbering: Some(AutoNumbering {
                counter: "step".to_string(),
                prefix: "Step ".to_string(),
                suffix: ": ".to_string(),
                format: NumberingFormat::Decimal,
                reset_on: Some(StyleId::new("heading-1")),
            }),
            outline_level: None,
            decoration: BlockDecoration::default(),
        });

        set.upsert(StyleDef {
            id: StyleId::new("callout"),
            name: "Callout".to_string(),
            built_in: false,
            font_family: "Sans".to_string(),
            font_size_pt: 11.5,
            font_weight: FontWeight::Medium,
            italic: false,
            line_height: 1.5,
            space_before_pt: 6.0,
            space_after_pt: 8.0,
            text_rgb: 0x4c1d95,
            align: TextAlign::Left,
            indent_pt: 0.0,
            list_kind: ListKind::None,
            drop_cap: false,
            keep_with_next: false,
            next_style: Some(StyleId::new("body")),
            numbering: None,
            outline_level: None,
            decoration: BlockDecoration {
                background_rgb: Some(0xf5f3ff),
                left_accent_rgb: Some(0x7c3aed),
                left_accent_pt: 3.0,
                border_rgb: None,
                border_pt: 0.0,
                padding_pt: 8.0,
            },
        });

        set
    }

    /// Style Set for Meeting Notes: `Action Item` auto-numbers (`AI-1`) and stays on `Action Item`.
    pub fn meeting_notes_preset() -> Self {
        let mut set = Self::default_presets();
        set.name = "Meeting Notes".to_string();

        set.upsert(StyleDef {
            id: StyleId::new("action-item"),
            name: "Action Item".to_string(),
            built_in: false,
            font_family: "Sans".to_string(),
            font_size_pt: 12.0,
            font_weight: FontWeight::Medium,
            italic: false,
            line_height: 1.45,
            space_before_pt: 4.0,
            space_after_pt: 4.0,
            text_rgb: 0x111827,
            align: TextAlign::Left,
            indent_pt: 0.0,
            list_kind: ListKind::CustomStyle,
            drop_cap: false,
            keep_with_next: false,
            next_style: Some(StyleId::new("action-item")),
            numbering: Some(AutoNumbering {
                counter: "action".to_string(),
                prefix: "AI-".to_string(),
                suffix: " · ".to_string(),
                format: NumberingFormat::Decimal,
                reset_on: Some(StyleId::new("heading-1")),
            }),
            outline_level: None,
            decoration: BlockDecoration::default(),
        });

        set
    }

    pub fn upsert(&mut self, style: StyleDef) {
        self.styles.insert(style.id.clone(), style);
    }

    pub fn get(&self, id: &StyleId) -> Option<&StyleDef> {
        self.styles.get(id)
    }

    /// The outline depth of a style: its declared level, falling back to the built-in
    /// heading ids so documents saved before the field existed still outline correctly.
    pub fn outline_level_of(&self, id: &StyleId) -> Option<u8> {
        if let Some(level) = self.styles.get(id).and_then(|def| def.outline_level) {
            return Some(level);
        }
        match id.as_str() {
            "heading-1" => Some(1),
            "heading-2" => Some(2),
            "heading-3" => Some(3),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, id: &StyleId) -> Option<&mut StyleDef> {
        self.styles.get_mut(id)
    }

    /// Creates a new custom style cloned from `base`, generating a unique slug [`StyleId`].
    pub fn create_custom(
        &mut self,
        name: impl Into<String>,
        base: &StyleId,
    ) -> Result<StyleId, CoreError> {
        let template = self
            .styles
            .get(base)
            .ok_or_else(|| CoreError::UnknownStyle(base.0.clone()))?
            .clone();
        let name = name.into();
        let slug = slugify(&name);
        let mut candidate = StyleId::new(slug.clone());
        let mut suffix = 2u32;
        while self.styles.contains_key(&candidate) {
            candidate = StyleId::new(format!("{slug}-{suffix}"));
            suffix += 1;
        }
        self.styles.insert(
            candidate.clone(),
            StyleDef {
                id: candidate.clone(),
                name,
                built_in: false,
                // A number of its own: cloning a numbered style must not keep sharing the base
                // style's counter, or both styles would interleave `Q1.`, `Q2.`, `Q3.`.
                numbering: template.numbering.map(|mut num| {
                    num.counter = candidate.0.clone();
                    num
                }),
                // A self-flow (`action-item` -> `action-item`) clones to a self-flow on the
                // new style; flows to other styles are inherited unchanged.
                next_style: match &template.next_style {
                    Some(next) if next == base => Some(candidate.clone()),
                    other => other.clone(),
                },
                ..template
            },
        );
        Ok(candidate)
    }

    /// Removes a user-created style. Built-in styles cannot be deleted.
    pub fn remove(&mut self, id: &StyleId) -> Result<StyleDef, CoreError> {
        let Some(existing) = self.styles.get(id) else {
            return Err(CoreError::UnknownStyle(id.0.clone()));
        };
        if existing.built_in {
            return Err(CoreError::CannotDeleteBuiltInStyle(id.0.clone()));
        }
        self.styles
            .remove(id)
            .ok_or_else(|| CoreError::UnknownStyle(id.0.clone()))
    }

    pub fn iter(&self) -> impl Iterator<Item = &StyleDef> {
        self.styles.values()
    }

    /// Ordered display sequence placing canonical document hierarchy first, followed by custom styles.
    pub fn ordered_styles(&self) -> Vec<&StyleDef> {
        const ORDER: &[&str] = &[
            "title",
            "heading-1",
            "heading-2",
            "heading-3",
            "body",
            "quote",
            "code",
        ];
        let mut out = Vec::with_capacity(self.styles.len());
        for &key in ORDER {
            if let Some(def) = self.styles.get(&StyleId::new(key)) {
                out.push(def);
            }
        }
        for def in self.styles.values() {
            if !ORDER.contains(&def.id.as_str()) {
                out.push(def);
            }
        }
        out
    }

    /// Resolves which style a newly-inserted block after `current` should use.
    pub fn next_style_for(&self, current: &StyleId) -> Result<StyleId, CoreError> {
        let def = self
            .styles
            .get(current)
            .ok_or_else(|| CoreError::UnknownStyle(current.0.clone()))?;
        match &def.next_style {
            Some(next) if self.styles.contains_key(next) => Ok(next.clone()),
            _ => Ok(current.clone()),
        }
    }
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "custom-style".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_and_roman_tokens_past_26() {
        let alpha_cases = [
            (0u32, "0"),
            (1, "a"),
            (26, "z"),
            (27, "aa"),
            (28, "ab"),
            (52, "az"),
            (53, "ba"),
            (703, "aaa"),
        ];
        for (index, expected) in alpha_cases {
            assert_eq!(alpha_token(index, b'a'), expected, "lower alpha {index}");
            assert_eq!(alpha_token(index, b'A'), expected.to_uppercase(), "upper alpha {index}");
        }
        assert_eq!(roman_token(0), "0");
        assert_eq!(roman_token(2026), "MMXXVI");
    }

    #[test]
    fn next_style_flow_table() {
        let set = StyleSet::assignment_qa_preset();
        let cases = [
            ("title flows to body", "title", Ok("body")),
            ("heading-1 flows to body", "heading-1", Ok("body")),
            ("body stays body", "body", Ok("body")),
            ("question flows to answer", "question", Ok("answer")),
            ("answer flows back to question", "answer", Ok("question")),
            (
                "unknown style errors",
                "missing",
                Err(CoreError::UnknownStyle("missing".to_string())),
            ),
        ];

        for (name, current, expected) in cases {
            let actual = set
                .next_style_for(&StyleId::new(current))
                .map(|id| id.0);
            let expected = expected.map(str::to_string);
            assert_eq!(actual, expected, "case: {name}");
        }
    }

    #[test]
    fn auto_numbering_and_list_markers_table() {
        let cases = [
            ("decimal question", "Q", ". ", NumberingFormat::Decimal, 1, "Q1. "),
            ("decimal tenth", "Q", ". ", NumberingFormat::Decimal, 10, "Q10. "),
            ("upper alpha", "(", ")", NumberingFormat::UpperAlpha, 2, "(B)"),
            ("lower alpha", "", ") ", NumberingFormat::LowerAlpha, 3, "c) "),
            ("upper roman", "Section ", ": ", NumberingFormat::UpperRoman, 4, "Section IV: "),
        ];

        for (name, prefix, suffix, format, index, expected) in cases {
            let rule = AutoNumbering {
                counter: "c".to_string(),
                prefix: prefix.to_string(),
                suffix: suffix.to_string(),
                format,
                reset_on: None,
            };
            assert_eq!(rule.format_label(index), expected, "case: {name}");
        }

        let list_cases = [
            ("none marker", ListKind::None, 1, None),
            ("bullet marker", ListKind::Bullet, 1, Some("•  ")),
            ("dash marker", ListKind::Dash, 2, Some("–  ")),
            ("decimal marker", ListKind::Decimal, 3, Some("3.  ")),
            ("lettered marker", ListKind::LowerAlpha, 2, Some("b)  ")),
        ];
        for (name, kind, idx, expected) in list_cases {
            assert_eq!(
                kind.format_marker(idx).as_deref(),
                expected,
                "case: {name}"
            );
        }
    }

    #[test]
    fn custom_style_create_and_remove_rules() {
        let mut set = StyleSet::default_presets();
        let first = set.create_custom("Key Takeaway", &StyleId::new("body"));
        assert_eq!(first, Ok(StyleId::new("key-takeaway")));

        let duplicate = set.create_custom("Key Takeaway", &StyleId::new("body"));
        assert_eq!(duplicate, Ok(StyleId::new("key-takeaway-2")));

        assert_eq!(
            set.remove(&StyleId::new("body")),
            Err(CoreError::CannotDeleteBuiltInStyle("body".to_string()))
        );
        assert!(set.remove(&StyleId::new("key-takeaway")).is_ok());
        assert!(set.get(&StyleId::new("key-takeaway")).is_none());
    }

    #[test]
    fn custom_style_from_a_numbered_style_numbers_on_its_own_counter() {
        let mut set = StyleSet::assignment_qa_preset();
        let id = StyleId::new("follow-up");
        assert_eq!(
            set.create_custom("Follow Up", &StyleId::new("question")),
            Ok(id.clone())
        );
        let counter = |style: &str| {
            set.get(&StyleId::new(style))
                .and_then(|def| def.numbering.as_ref())
                .map(|num| num.counter.clone())
        };
        assert_eq!(counter("follow-up"), Some("follow-up".to_string()));
        assert_eq!(counter("question"), Some("question".to_string()));
        // A self-flowing base (`action-item` -> itself) clones to a self-flow on the clone,
        // not a flow back into the original style.
        let mut notes = StyleSet::meeting_notes_preset();
        let mine = notes.create_custom("My Action", &StyleId::new("action-item"));
        assert_eq!(mine, Ok(StyleId::new("my-action")));
        assert_eq!(
            notes.next_style_for(&StyleId::new("my-action")),
            Ok(StyleId::new("my-action")),
            "clone of a self-flowing style flows to itself"
        );
        // A flow to a *different* style is inherited unchanged (question -> answer).
        assert_eq!(set.next_style_for(&id), Ok(StyleId::new("answer")));
    }
}
