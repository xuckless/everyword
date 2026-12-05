//! Unified cross-platform `everyword` theme and frosted-glass backdrop materials.
//!
//! Uses a soft light-gray workspace (light mode) and luminous slate-gray workspace (dark mode)
//! — never pure OLED black — with dense desktop Apple Pages control metrics.

use parallax::gpui::{BackdropMaterial, Hsla, px, rgb};
use parallax::platform::behaviour::Behaviour;
use parallax::widgets::{Appearance, ControlSize, Theme};

/// Unified `everyword` theme across all platforms, derived from Parallax's neutral baseline.
pub fn everyword_theme(appearance: Appearance, behaviour: &Behaviour) -> Theme {
    let mut theme = Theme::neutral(appearance, behaviour);

    // Declarative palette per appearance: never pure OLED black (#000000).
    let (bg, muted, surface, border, fg, muted_fg, primary) = match appearance {
        Appearance::Light => (
            0xe8eaee, // soft light-gray workspace backdrop
            0xe2e5ea, // subtle secondary chrome
            0xf4f5f7, // frosted glass panel tint
            0xd1d5db, // crisp hairline border
            0x111827, // high-contrast ink
            0x4b5563, // secondary ink
            0x2563eb, // brand blue accent
        ),
        Appearance::Dark => (
            0x2c2f36, // luminous charcoal gray (never pure OLED black)
            0x343842, // elevated slate workspace
            0x3a3f4b, // frosted glass panel tint
            0x4b5160, // subtle border
            0xf3f4f6, // crisp light ink
            0x9ca3af, // secondary ink
            0x60a5fa, // luminous blue accent
        ),
    };

    theme.colors.background = rgb(bg).into();
    theme.colors.muted = rgb(muted).into();
    theme.colors.surface = rgb(surface).into();
    theme.colors.border = rgb(border).into();
    theme.colors.foreground = rgb(fg).into();
    theme.colors.muted_foreground = rgb(muted_fg).into();
    theme.colors.primary = rgb(primary).into();

    // Dense desktop Apple Pages proportions (compact controls, no oversized mobile touch padding).
    theme.size.min_touch_target = px(24.);
    let mut small = theme.size.control(ControlSize::Small);
    small.height = px(26.);
    small.padding_x = px(8.);
    small.gap = px(4.);
    theme.size.controls[ControlSize::Small as usize] = small;
    theme.text.label.size = px(12.);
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
