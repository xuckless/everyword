//! Unified Dark Chrome + Purple Accent theme and frosted-glass materials for `everyword`.
//!
//! Styled purely through Parallax `Theme` tokens, `PartTokens`, and `ThemeStyles` data sheets
//! to match the Apple Pages dark editor chrome with rich purple accents.

use parallax::gpui::{BackdropMaterial, Hsla, Styled as _, px, rgb};
use parallax::platform::behaviour::Behaviour;
use parallax::widgets::{
    Appearance, ButtonGroupPart, ControlSize, PopoverPart, SegmentedPart, SelectPart,
    SpinButtonPart, State, StyleSheet, Theme,
};

/// Editor chrome palette tokens (Dark Chrome + Purple Accents).
pub struct ChromeColors;

impl ChromeColors {
    /// Deep neutral dark surround behind the white paper sheets.
    pub const WORKSPACE_BG: u32 = 0x16161a;
    /// Frosted top toolbar & right inspector surface.
    pub const PANEL_BG: u32 = 0x242429;
    /// Elevated capsule / input well fill inside toolbar & inspector.
    pub const CONTROL_BG: u32 = 0x32323a;
    /// Hovered capsule / button fill.
    pub const CONTROL_HOVER: u32 = 0x3d3d47;
    /// Subtle hairline divider & control border.
    pub const BORDER: u32 = 0x3c3c46;
    /// Crisp primary chrome label ink.
    pub const FOREGROUND: u32 = 0xf4f4f7;
    /// Muted secondary chrome label ink.
    pub const MUTED_FG: u32 = 0x9d9da8;
    /// Rich purple accent (active pills, segmented thumb, caret, selection, focus ring).
    pub const PURPLE: u32 = 0x8b5cf6;
    /// Deeper purple fill for active segmented / toggle pills with crisp white text.
    pub const PURPLE_ACTIVE: u32 = 0x7c3aed;
    /// Soft purple tint for subtle badges and toolbar icon highlights.
    pub const PURPLE_SOFT: u32 = 0xa78bfa;

    // macOS traffic-light window dots on the far left of the unified toolbar.
    pub const TRAFFIC_CLOSE: u32 = 0xff5f57;
    pub const TRAFFIC_MINIMIZE: u32 = 0xfebc2e;
    pub const TRAFFIC_ZOOM: u32 = 0x28c840;

    // Crisp white paper sheet tokens.
    pub const PAPER_BG: u32 = 0xffffff;
    pub const PAPER_BORDER: u32 = 0xd4d4d8;
    pub const TABLE_HEADER_BG: u32 = 0xf4f4f6;
    pub const TABLE_GRID: u32 = 0xd1d5db;
}

/// Builds the unified `everyword` Dark Chrome + Purple Accent [`Theme`] via Parallax data sheets.
pub fn everyword_theme(behaviour: &Behaviour) -> Theme {
    let mut theme = Theme::neutral(Appearance::Dark, behaviour);

    let workspace: Hsla = rgb(ChromeColors::WORKSPACE_BG).into();
    let panel: Hsla = rgb(ChromeColors::PANEL_BG).into();
    let control: Hsla = rgb(ChromeColors::CONTROL_BG).into();
    let control_hover: Hsla = rgb(ChromeColors::CONTROL_HOVER).into();
    let border: Hsla = rgb(ChromeColors::BORDER).into();
    let fg: Hsla = rgb(ChromeColors::FOREGROUND).into();
    let muted_fg: Hsla = rgb(ChromeColors::MUTED_FG).into();
    let purple: Hsla = rgb(ChromeColors::PURPLE).into();
    let purple_active: Hsla = rgb(ChromeColors::PURPLE_ACTIVE).into();

    theme.colors.background = workspace;
    theme.colors.surface = panel;
    theme.colors.muted = control;
    theme.colors.border = border;
    theme.colors.foreground = fg;
    theme.colors.muted_foreground = muted_fg;
    theme.colors.primary = purple_active;
    theme.colors.primary_foreground = rgb(0xffffff).into();
    theme.colors.secondary = control;
    theme.colors.secondary_foreground = fg;
    theme.colors.ring = purple;

    // Dense desktop Apple Pages control proportions (sleek 26-28px controls, stacked ⌃⌄ steppers).
    theme.size.min_touch_target = px(24.);
    let mut small = theme.size.control(ControlSize::Small);
    small.height = px(26.);
    small.padding_x = px(8.);
    small.gap = px(4.);
    small.icon_size = px(14.);
    theme.size.controls[ControlSize::Small as usize] = small;

    let mut medium = theme.size.control(ControlSize::Medium);
    medium.height = px(28.);
    medium.padding_x = px(9.);
    medium.gap = px(5.);
    medium.icon_size = px(15.);
    theme.size.controls[ControlSize::Medium as usize] = medium;

    theme.text.label.size = px(12.);
    theme.text.body.size = px(12.5);
    theme.text.caption.size = px(11.);

    // Enable stacked up/down arrows (`⌃` over `⌄`) on every `SpinButton`, matching Pages (`13 pt ⌃⌄`).
    theme.parts.stepper.enabled = true;
    theme.parts.pill.enabled = true;

    // SegmentedControl (`Style | Layout | More`): dark recessed track + vivid purple active thumb.
    theme.styles.segmented = StyleSheet::default()
        .part(SegmentedPart::Track, move |s| {
            s.bg(rgb(0x1c1c21))
                .rounded(px(6.))
                .border_1()
                .border_color(border)
        })
        .part(SegmentedPart::Thumb, move |s| {
            s.bg(purple_active).rounded(px(5.))
        })
        .part(SegmentedPart::Label, move |s| s.text_xs().text_color(fg));

    // Connected ButtonGroup (`B | I | U | S`, Alignment, Indent, Toolbar capsules): purple when selected.
    theme.styles.button_group = StyleSheet::default()
        .part(ButtonGroupPart::Item, move |s| {
            s.bg(control)
                .border_1()
                .border_color(border)
                .text_color(fg)
        })
        .part_state(ButtonGroupPart::Item, State::Hovered, move |s| {
            s.bg(control_hover)
        })
        .part_state(ButtonGroupPart::Item, State::Selected, move |s| {
            s.bg(purple_active)
                .border_color(purple)
                .text_color(rgb(0xffffff))
        });

    // Select dropdowns (Font Family, Weight, Character Styles, Bullets, Zoom): sleek dark Pages well.
    theme.styles.select = StyleSheet::default()
        .part(SelectPart::Trigger, move |s| {
            s.bg(control)
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .text_color(fg)
        })
        .part_state(SelectPart::Trigger, State::Hovered, move |s| {
            s.bg(control_hover)
        })
        .part(SelectPart::Surface, move |s| {
            s.bg(rgb(0x282830))
                .rounded(px(8.))
                .border_1()
                .border_color(border)
        });

    // SpinButton (`13 pt ⌃⌄`, `Lines 2 ⌃⌄`, `0 pt ⌃⌄`): compact dark well.
    theme.styles.spin_button = StyleSheet::default()
        .part(SpinButtonPart::Root, move |s| {
            s.bg(control)
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .h(px(28.))
        })
        .part(SpinButtonPart::Entry, move |s| s.text_xs().text_color(fg));

    // Popover surfaces (Style Drawer, Color Picker, Gear Menu, Image Staging): dark frosted panel.
    theme.styles.popover = StyleSheet::default().part(PopoverPart::Surface, move |s| {
        s.bg(rgb(0x282830))
            .rounded(px(10.))
            .border_1()
            .border_color(border)
    });

    theme
}

/// Frosted glass backdrop material with a clean theme-token solid fallback.
pub fn frosted_backdrop(tint: Hsla, frost: f32, milk: f32) -> BackdropMaterial {
    let mut material = BackdropMaterial::glass();
    material.frost = frost;
    material.milk = milk;
    material.tint = tint;
    material.fallback = tint;
    material
}
