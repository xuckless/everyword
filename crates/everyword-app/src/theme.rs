//! `everyword` design tokens, `4px` + golden-ratio (`φ = 1.618`) grid metrics, Wubble coloured-frost
//! WGSL shaders, and borderless `CreatorStudio` (`Athas`) Parallax theme.

use std::time::Duration;

use parallax::gpui::{
    App, BackdropMaterial, BoxShadow, CornerShape, CustomMaterial, FontWeight, Global, Hsla,
    ShaderId, Styled, point, px, relative, rgb, size, transparent_black,
};
use parallax::motion::Timing;
use parallax::platform::behaviour::Behaviour;
use parallax::widgets::checkbox::elastic::{CheckboxMetrics, CheckboxTuning, ElasticCheckboxTokens};
use parallax::widgets::choice_kit::ChoiceBase;
use parallax::widgets::switch::elastic::{ElasticSwitchTokens, SwitchBase, SwitchMetrics, SwitchTuning};
use parallax::widgets::text_field::TextFieldPart;
use parallax::widgets::{
    Appearance, ButtonGroupPart, ButtonPart, ButtonVariant, ControlSize, GlassTokens, Material,
    MaterialTokens, MenuOpen, MenuPart, PopoverPart, RingTokens, ScrollbarPart, SegmentedPart, SelectPart,
    ShadowTokens, SpinButtonPart, State, StyleSheet, Theme, TogglePart,
};

use crate::motion::{
    DROPDOWN_CLOSE_MS, EASE_IN, KNOB_STRETCH,
    POPOVER_START_SCALE, move_transition,
};

/// Exact palette tokens from `EveryAI CreatorStudio` (`studio.css`) and `Wubble` (`tokens.slint`).
pub struct ChromeColors;

impl ChromeColors {
    /// Deep obsidian stage (`--ground: #0B0C0F`).
    pub const WORKSPACE_BG: u32 = 0x0b0c0f;
    /// Subtle studio micro-dot / ambient lift (`#1B1D25`).
    pub const STAGE_DOT: u32 = 0x1b1d25;
    /// Solid fallback surface (`--surface: #15161B`).
    pub const PANEL_BG: u32 = 0x15161b;
    /// Floating menu & popover surface (`#1B1C23`).
    pub const MENU_BG: u32 = 0x1b1c23;
    /// Borderless secondary button, input & segmented track fill (`--raised: #1F2027`).
    pub const CONTROL_BG: u32 = 0x1f2027;
    /// Hovered control & sliding segmented indicator fill (`--raised-2: #282A33`).
    pub const CONTROL_HOVER: u32 = 0x282a33;
    /// Subtle structural hairline (`rgba(255,255,255,0.06)` solid equivalent `#23252E`).
    pub const BORDER: u32 = 0x23252e;
    /// Off-state of controls that must read against the chrome (checkbox box, switch track):
    /// 3.2:1 on `MENU_BG` (the theme's surface) and on `PANEL_BG`, WCAG 1.4.11 non-text
    /// contrast. Parallax's generic widgets pick the first colour role that reaches 3:1.
    pub const CONTROL_EDGE: u32 = 0x686a76;
    /// Primary chrome ink (`--ink: #ECECF1`).
    pub const FOREGROUND: u32 = 0xececf1;
    /// Secondary label ink (`--ink-2: #A0A1AC`).
    pub const MUTED_FG: u32 = 0xa0a1ac;
    /// Quiet tertiary metadata ink (`--ink-3: #686974`).
    pub const DIM_FG: u32 = 0x686974;

    /// Primary violet accent (`--violet: #8B6CFF`) — caret, focus ring, active tile stroke.
    pub const PURPLE: u32 = 0x8b6cff;
    /// Primary CTA button fill (`--violet-btn: #7656FA`).
    pub const PURPLE_ACTIVE: u32 = 0x7656fa;
    /// Primary CTA hover fill (`#8466FF`).
    pub const PURPLE_HOVER: u32 = 0x8466ff;
    /// Active tile recessed fill (`--violet-on: #241E3E`).
    pub const PURPLE_SURFACE: u32 = 0x241e3e;
    /// Soft lilac highlight (`--lilac: #C3B5FF`).
    pub const PURPLE_SOFT: u32 = 0xc3b5ff;

    /// Semantic status dots & pulses (never pills): Mint, Amber, Coral.
    pub const MINT: u32 = 0x5ed6a2;
    pub const AMBER: u32 = 0xf2b24c;
    pub const CORAL: u32 = 0xff7b6b;

    /// Subtle window control hover accents.
    pub const TRAFFIC_CLOSE: u32 = 0xff7b6b;
    pub const TRAFFIC_MINIMIZE: u32 = 0xf2b24c;
    pub const TRAFFIC_ZOOM: u32 = 0x5ed6a2;

    /// Archival warm paper sheet tokens (`#FCFCFA`, borderless shadow elevation).
    pub const PAPER_BG: u32 = 0xfcfcfa;
    pub const PAPER_INK: u32 = 0x111827;
    pub const TABLE_HEADER_BG: u32 = 0xf3f3ef;
    pub const TABLE_GRID: u32 = 0xe0e0da;
}

/// Strict `4px` spatial lattice + Golden Ratio (`φ ≈ 1.618`) layout constants.
/// Every margin, padding, control height, and column width is an exact multiple of `4px`.
pub struct Grid;

impl Grid {
    /// Base grid unit (`4px`).
    pub const U: f32 = 4.0;
    /// Outer client shadow / resize inset on floating CSD windows (`12px = 3u`).
    pub const CSD_INSET: f32 = 12.0;
    /// Window continuous squircle corner radius (`20px = 5u`).
    pub const WINDOW_RADIUS: f32 = 20.0;
    /// Symmetric gap between window edge and floating glass chrome (`12px = 3u` on all 4 sides).
    pub const CHROME_MARGIN: f32 = 12.0;
    /// Floating Command Bar height (`48px = 12u`: `8px` pad top/bottom + `32px` controls).
    pub const BAR_HEIGHT: f32 = 48.0;
    /// Floating Command Bar continuous corner radius (`16px = 4u`; inner `8px` pad → `8px` controls!).
    pub const BAR_RADIUS: f32 = 16.0;
    /// Uniform interactive control height across Command Bar and Inspector (`32px = 8u`).
    pub const CONTROL_H: f32 = 32.0;
    /// Inspector row label size, px (also the generic switch and checkbox labels).
    pub const LABEL_FONT: f32 = 13.0;
    /// Compact secondary control height (`28px = 7u`).
    pub const CONTROL_SM_H: f32 = 28.0;
    /// Small control border radius (`8px = 2u`, concentric inside `16px` bar with `8px` pad).
    pub const CONTROL_RADIUS: f32 = 8.0;
    /// Concentric inner segment/thumb radius inside a `2px`-padded `8px` well (`6px`).
    pub const INNER_RADIUS: f32 = 6.0;
    /// Floating menu & popover corner radius (`12px = 3u`, `4px` pad → `8px` row radius).
    pub const MENU_RADIUS: f32 = 12.0;

    /// Top Y offset where the floating Inspector starts (`12 + 48 + 12 = 72px = 18u`).
    pub const INSPECTOR_TOP: f32 = Self::CHROME_MARGIN + Self::BAR_HEIGHT + Self::CHROME_MARGIN;
    /// Default floating Inspector width (`304px = 76u`).
    pub const INSPECTOR_DEFAULT_W: f32 = 304.0;
    pub const INSPECTOR_MIN_W: f32 = 276.0;
    pub const INSPECTOR_MAX_W: f32 = 400.0;
    /// Inspector continuous corner radius (`20px = 5u`).
    pub const INSPECTOR_RADIUS: f32 = 20.0;
    /// Symmetric 4-sided Inspector inner padding (`16px = 4u` → `272px` content column at `304px` width).
    pub const INSPECTOR_PAD: f32 = 16.0;
    /// Golden-ratio (`φ ≈ 1.618`) right-hand control width inside the `272px` Inspector column:
    /// `164px` label + `12px` gap + `96px` control = `272px` (`168 / 104 ≈ 1.615 ≈ φ`).
    pub const INSPECTOR_CTRL_W: f32 = 96.0;
    pub const INSPECTOR_ROW_GAP: f32 = 8.0;
    pub const INSPECTOR_SECTION_GAP: f32 = 16.0;

    /// Canvas top clearance so Page 1 sits with symmetric breathing room below the floating Command Bar (`76px = 19u`).
    pub const CANVAS_TOP_PAD: f32 = 76.0;
    /// Gap between consecutive physical pages (`32px = 8u`).
    pub const PAGE_GAP: f32 = 32.0;
}

/// Concentric inner radius helper (`R_inner = max(R_outer - inset, 0)`), preventing corner bleed.
pub const fn concentric_radius(outer: f32, inset: f32) -> f32 {
    let r = outer - inset;
    if r > 0.0 { r } else { 0.0 }
}

/// Applies iOS/CreatorStudio continuous superellipse corners (`CornerShape::Continuous`).
pub fn continuous<S: Styled>(el: S, radius_px: f32) -> S {
    el.rounded(px(radius_px))
        .corner_shape(CornerShape::Continuous)
}

/// Registered GPU shader handles stored in a GPUI global (`None` if headless/unsupported).
#[derive(Clone, Copy, Default)]
pub struct RegisteredShaders {
    pub frost: Option<ShaderId>,
    pub stage: Option<ShaderId>,
}

impl Global for RegisteredShaders {}

/// Ported directly from `wubble/slint/shaders/glass.wgsl` (`FROST = vec3(0.115, 0.85, 2.7)`):
/// Two deep blur pyramid taps, dark obsidian frosted floor with lifted background chroma,
/// fixed broad soft light, and a `1px` soft inner material rim.
const WUBBLE_FROST_WGSL: &str = "// material prelude 1
fn material(i: MaterialInput) -> vec4<f32> {
    let lp = i.size * vec2<f32>(0.35, 0.15);
    let blur_px = max(i.params[0].z, 18.0);
    let tier = clamp(i.params[0].w, 0.0, 2.0);
    let tint = i.params[1].xyz;
    let tint_amt = i.params[1].w;

    let half_sz = i.size * 0.5;
    let bezel = clamp(min(half_sz.x, half_sz.y) * 0.35, 6.0, 18.0);
    let edge_t = clamp(1.0 + i.sdf / bezel, 0.0, 1.0);
    let refract_off = -i.normal * edge_t * edge_t * bezel * 0.22;

    let b_near = backdrop(i.local + refract_off, blur_px);
    let b_deep = backdrop(i.local + refract_off, blur_px * 1.85);
    let b_mix = mix(b_near, b_deep, clamp(0.45 + tier * 0.25, 0.0, 1.0));

    let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
    let bg_l = dot(b_mix, luma_w);
    let chroma = b_mix - vec3<f32>(bg_l);
    let floor_l = 0.078 + 0.012 * tier;
    var col = vec3<f32>(floor_l + bg_l * 0.16) + chroma * 1.65;
    col = mix(col, tint, tint_amt);

    let gs = max(i.size.x, i.size.y) * 0.55;
    let dp = i.local - lp;
    let glow_k = exp(-dot(dp, dp) / max(2.0 * gs * gs, 1.0));
    col = col + vec3<f32>(glow_k * 0.026);

    let to_light = lp - i.local;
    let dir_len = sqrt(dot(to_light, to_light) + 0.001);
    let facing = max(0.0, dot(-i.normal, to_light / dir_len));
    let rim_k = exp(i.sdf / 1.35) * step(i.sdf, 0.0);
    col = col + vec3<f32>(rim_k * (0.052 + 0.048 * facing * facing));

    let grain = (fract(sin(dot(i.local * i.scale, vec2<f32>(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(col, 0.90 + 0.03 * tier);
}
";

/// Obsidian architectural stage shader (`CreatorStudio` `#0B0C0F` ground + `24px` anti-aliased
/// micro-grid + subtle top-center studio spotlight).
const STUDIO_STAGE_WGSL: &str = "// material prelude 1
fn material(i: MaterialInput) -> vec4<f32> {
    let scroll_y = i.params[0].z;

    let base = vec3<f32>(0.0431, 0.0471, 0.0588);
    let top_center = vec2<f32>(i.size.x * 0.5, i.size.y * 0.18);
    let dc = (i.local - top_center) / max(i.size, vec2<f32>(1.0));
    let vignette = exp(-dot(dc, dc) * 2.6) * 0.026;

    let grid_step = 24.0;
    let gp = vec2<f32>(i.local.x, i.local.y + scroll_y);
    let cell = gp - floor(gp / grid_step) * grid_step - vec2<f32>(grid_step * 0.5);
    let dist = sqrt(dot(cell, cell));
    let aa = 0.85 / max(i.scale, 1.0);
    let dot_mask = 1.0 - smoothstep(1.05 - aa, 1.05 + aa, dist);
    let dot_col = vec3<f32>(0.118, 0.125, 0.160);

    var col = base + vec3<f32>(vignette);
    col = mix(col, dot_col, dot_mask * 0.65);

    let grain = (fract(sin(dot(i.local * i.scale, vec2<f32>(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
    return vec4<f32>(clamp(col + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
";

/// Registers `everyword`'s custom WGSL shaders once at startup.
pub fn register_shaders(cx: &mut App) {
    let frost = match cx.register_material_shader(WUBBLE_FROST_WGSL) {
        Ok(id) => Some(id),
        Err(err) => {
            log::warn!("frost shader fallback active: {err}");
            None
        }
    };
    let stage = match cx.register_material_shader(STUDIO_STAGE_WGSL) {
        Ok(id) => Some(id),
        Err(err) => {
            log::warn!("stage shader fallback active: {err}");
            None
        }
    };
    cx.set_global(RegisteredShaders { frost, stage });
}

/// Applies Wubble's coloured-frost glass material to `el` (`tier`: `0.0` command bar, `1.0` drawer/sheet),
/// with a fixed directional edge and surface light, with clean fallback to `BackdropMaterial::glass()`.
pub fn apply_frost_glass<S: Styled>(
    el: S,
    cx: &App,
    blur_px: f32,
    tier: f32,
) -> S {
    let fallback: Hsla = rgb(ChromeColors::PANEL_BG).opacity(0.94).into();
    let shaders = cx.try_global::<RegisteredShaders>().copied().unwrap_or_default();
    if let Some(shader_id) = shaders.frost {
        let custom = CustomMaterial::new(shader_id, fallback)
            .reach(blur_px * 2.0)
            .param(
                0,
                [
                    0.,
                    0.,
                    blur_px,
                    tier,
                ],
            )
            .param(1, [0.090, 0.094, 0.122, 0.42]);
        el.backdrop(custom)
    } else {
        el.backdrop(frosted_backdrop(fallback, blur_px, 0.28))
    }
}

/// Applies the obsidian architectural stage shader behind the paginated canvas.
pub fn apply_stage_backdrop<S: Styled>(
    el: S,
    cx: &App,
    scroll_y: f32,
) -> S {
    let fallback: Hsla = rgb(ChromeColors::WORKSPACE_BG).into();
    let shaders = cx.try_global::<RegisteredShaders>().copied().unwrap_or_default();
    if let Some(shader_id) = shaders.stage {
        let custom = CustomMaterial::new(shader_id, fallback).param(
            0,
            [0., 0., scroll_y, 0.],
        );
        el.backdrop(custom)
    } else {
        el.bg(fallback)
    }
}

/// Elevated glass drop shadow (`CreatorStudio` floating panel elevation).
pub fn floating_panel_shadows() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgb(0x000000).opacity(0.18).into(),
        offset: point(px(0.), px(2.)),
        blur_radius: px(4.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Short contact shadow keeps the paper edge distinct from the desk.
pub fn paper_sheet_shadows() -> [BoxShadow; 1] {
    [BoxShadow {
        color: rgb(0x000000).opacity(0.2).into(),
        offset: point(px(0.), px(1.)),
        blur_radius: px(3.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Builds the unified `everyword` theme via Parallax tokens:
/// - Borderless (`border: 0`) `#1F2027` / `#282A33` Athas controls
/// - Restrained `#7656FA` / `#8B6CFF` violet accent
/// - `200ms` ease-out open / `160ms` ease-in close (`-20%` exits) from `0.95` trigger anchor
/// - `28%` knob and indicator stretch with an underdamped spring
pub fn everyword_theme(behaviour: &Behaviour) -> Theme {
    let mut theme = Theme::neutral(Appearance::Dark, behaviour);

    let ground: Hsla = rgb(ChromeColors::WORKSPACE_BG).into();
    let surface: Hsla = rgb(ChromeColors::PANEL_BG).into();
    let menu_bg: Hsla = rgb(ChromeColors::MENU_BG).into();
    let raised: Hsla = rgb(ChromeColors::CONTROL_BG).into();
    let raised_hover: Hsla = rgb(ChromeColors::CONTROL_HOVER).into();
    let border_rim: Hsla = Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: 0.06,
    };
    let ink: Hsla = rgb(ChromeColors::FOREGROUND).into();
    let ink_2: Hsla = rgb(ChromeColors::MUTED_FG).into();
    let violet: Hsla = rgb(ChromeColors::PURPLE).into();
    let violet_btn: Hsla = rgb(ChromeColors::PURPLE_ACTIVE).into();
    let violet_hover: Hsla = rgb(ChromeColors::PURPLE_HOVER).into();
    let violet_on: Hsla = rgb(ChromeColors::PURPLE_SURFACE).into();
    let none = transparent_black();

    theme.colors.background = ground;
    theme.colors.surface = menu_bg;
    theme.colors.surface_foreground = ink;
    theme.colors.muted = raised;
    theme.colors.muted_foreground = ink_2;
    theme.colors.border = border_rim;
    theme.colors.input = rgb(ChromeColors::CONTROL_EDGE).into();
    theme.colors.foreground = ink;
    theme.colors.primary = violet_btn;
    theme.colors.primary_hover = violet_hover;
    theme.colors.primary_active = violet;
    theme.colors.primary_foreground = rgb(0xffffff).into();
    theme.colors.secondary = raised;
    theme.colors.secondary_hover = raised_hover;
    theme.colors.secondary_active = raised_hover;
    theme.colors.secondary_foreground = ink;
    theme.colors.accent = raised;
    theme.colors.accent_foreground = ink;
    theme.colors.danger = rgb(ChromeColors::CORAL).into();
    theme.colors.ring = violet;
    theme.colors.selection = violet.opacity(0.28);
    theme.colors.shadow = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.48,
    };

    // Strict 4px grid control sizes (`28px` Small, `32px` Medium, `36px` Large).
    theme.size.list_max_height = px(224.);
    theme.size.min_touch_target = px(Grid::CONTROL_SM_H);
    theme.size.border_width = px(0.);
    theme.size.focus_ring_width = px(1.5);
    theme.size.overlay_offset = px(6.);
    theme.size.overlay_margin = px(12.);
    theme.size.overlay_padding = px(4.);

    let mut small = theme.size.control(ControlSize::Small);
    small.height = px(Grid::CONTROL_SM_H);
    small.padding_x = px(8.);
    small.gap = px(4.);
    small.icon_size = px(14.);
    theme.size.controls[ControlSize::Small as usize] = small;

    let mut medium = theme.size.control(ControlSize::Medium);
    medium.height = px(Grid::CONTROL_H);
    medium.padding_x = px(12.);
    medium.gap = px(8.);
    medium.icon_size = px(16.);
    theme.size.controls[ControlSize::Medium as usize] = medium;

    // Toggle metrics (`CreatorStudio` `42×24` proportion scaled to `40×24` on the `4px` grid, `18px` knob -> `+12%` = `20.2px` when pressed/moving).
    for t in &mut theme.size.toggles {
        t.indicator = px(16.);
        t.mark = px(8.);
        t.mark_stroke = px(2.);
        t.switch_width = px(40.);
        t.switch_height = px(24.);
        t.switch_inset = px(3.);
    }
    theme.parts.switch_thumb.off = Some(size(px(18.), px(18.)));
    theme.parts.switch_thumb.on = Some(size(px(18.), px(18.)));
    theme.parts.switch_thumb.pressed = Some(size(px(20.2), px(18.)));

    theme.size.nav.segmented_height = px(36.);
    theme.size.nav.segmented_inset = px(4.);

    // Concentric radii (`6px`, `8px`, `12px`).
    theme.radius.sm = px(Grid::INNER_RADIUS);
    theme.radius.md = px(Grid::CONTROL_RADIUS);
    theme.radius.lg = px(Grid::MENU_RADIUS);

    // Harmonic φ^(1/3) type scale: 11 · 13 · 15 · 20px, zero negative kerning.
    theme.text.caption.size = px(11.);
    theme.text.label_small.size = px(12.);
    theme.text.label.size = px(13.);
    theme.text.body_small.size = px(12.);
    theme.text.body.size = px(13.);
    theme.text.title.size = px(15.);
    theme.text.display.size = px(20.);

    theme.shadow = ShadowTokens::elevations(theme.colors.shadow);

    // 20-Law Motion tokens on all Parallax widgets:
    // - Law #1, #2, #10, #11, #15: 200ms ease-out open from 0.95 anchor, 160ms (-20%) ease-in close
    theme.motion.open = move_transition();
    theme.motion.close = Timing::new(Duration::from_millis(DROPDOWN_CLOSE_MS), EASE_IN).into();
    theme.motion.hover = move_transition();
    theme.motion.toggle = move_transition();
    theme.motion.fast_spatial = move_transition();
    theme.motion.indicator = move_transition();
    theme.motion.sheet = move_transition();
    theme.motion.dialog = Some(move_transition());

    theme.parts.menu_open = MenuOpen::FromAnchor {
        start_scale: POPOVER_START_SCALE,
    };
    theme.parts.stepper.enabled = true;
    theme.parts.pill.enabled = true;
    theme.parts.ring = {
        let mut ring: RingTokens = theme.parts.ring;
        ring.width = Some(px(1.5));
        ring.offset = px(2.);
        ring.animate = true;
        ring
    };

    // Frosted glass material tokens with morph-from-trigger (Law #11), 28% indicator stretch (Law #5), and edge fade (Law #17).
    let mut materials = MaterialTokens::solid(&theme.colors);
    let glass_tint = surface.opacity(0.72);
    let menu_glass = Material::Backdrop(frosted_backdrop(glass_tint, 28., 0.28));
    materials.surface = menu_glass;
    materials.bar = menu_glass;
    materials.menu = menu_glass;
    materials.popover = menu_glass;
    materials.sheet = menu_glass;
    materials.sidebar = menu_glass;
    materials.glass = {
        let mut g = GlassTokens::NEUTRAL;
        g.morph = true;
        g.stretch = KNOB_STRETCH;
        g.edge_fade = 0.65;
        g
    };
    theme.material = materials;

    // ── Borderless CreatorStudio (`Athas`) Widget StyleSheets ──────────────────
    theme.styles.button = theme
        .styles
        .button
        .all(move |s| {
            s.part(ButtonPart::Surface, move |s| {
                s.rounded(px(Grid::CONTROL_RADIUS))
                    .border_0()
                    .border_color(none)
                    .font_weight(FontWeight::MEDIUM)
            })
        })
        .variant(ButtonVariant::Primary, move |s| {
            s.part(ButtonPart::Surface, move |s| {
                s.bg(violet_btn).text_color(rgb(0xffffff))
            })
            .part_state(ButtonPart::Surface, State::Hovered, move |s| {
                s.bg(violet_hover)
            })
        })
        .variant(ButtonVariant::Secondary, move |s| {
            s.part(ButtonPart::Surface, move |s| s.bg(raised).text_color(ink))
                .part_state(ButtonPart::Surface, State::Hovered, move |s| {
                    s.bg(raised_hover)
                })
        })
        .variant(ButtonVariant::Ghost, move |s| {
            s.part(ButtonPart::Surface, move |s| s.bg(none).text_color(ink_2))
                .part_state(ButtonPart::Surface, State::Hovered, move |s| {
                    s.bg(raised).text_color(ink)
                })
        });

    // SegmentedControl (`Style | Layout | More`): quiet `#1F2027` track + sliding `#282A33` thumb (`R=10` outer, `4px` inset -> `R=6` thumb).
    theme.styles.segmented = StyleSheet::default()
        .part(SegmentedPart::Track, move |s| {
            s.bg(raised).rounded(px(10.)).border_0()
        })
        .part(SegmentedPart::Thumb, move |s| {
            s.bg(raised_hover).rounded(px(6.))
        })
        .part(SegmentedPart::Label, move |s| {
            s.text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink_2)
        })
        .part_state(SegmentedPart::Label, State::Selected, move |s| {
            s.text_color(ink)
        });

    // Connected ButtonGroup: borderless `#1F2027` well, `#241E3E` + `1.5px` `#8B6CFF` ring when selected.
    theme.styles.button_group = StyleSheet::default()
        .part(ButtonGroupPart::Item, move |s| {
            s.bg(raised).border_0().text_color(ink_2)
        })
        .part_state(ButtonGroupPart::Item, State::Hovered, move |s| {
            s.bg(raised_hover).text_color(ink)
        })
        .part_state(ButtonGroupPart::Item, State::Selected, move |s| {
            s.bg(violet_on).text_color(ink)
        });

    // Select dropdowns: borderless `#1F2027` trigger (`32px`, `R=8`), `#1B1C23` floating menu (`R=12` continuous, `4px` pad -> `R=8` rows).
    // The scrollbar overlays the menu as a sibling of its rounded surface.
    // Let that surface paint the gutter so the track cannot square off its corners.
    theme.styles.scrollbar = theme.styles.scrollbar.part(ScrollbarPart::Track, move |s| s.bg(none));
    let menu_pad = theme.size.overlay_padding;
    let scroll_track = theme.lists.scrollbar_thumb_active + theme.lists.scrollbar_inset * 2.;
    theme.styles.select = StyleSheet::default()
        .part(SelectPart::Trigger, move |s| {
            s.bg(raised)
                .rounded(px(Grid::CONTROL_RADIUS))
                .border_0()
                .text_color(ink)
        })
        .part_state(SelectPart::Trigger, State::Hovered, move |s| {
            s.bg(raised_hover)
        })
        .part(SelectPart::Value, |s| s.line_height(relative(1.5)))
        .part(SelectPart::Option, |s| {
            s.w_full().line_height(relative(1.5))
        })
        // Parallax marks the hovered or keyboard-active row Selected, and the saved choice Checked.
        .part_state(SelectPart::Option, State::Selected, move |s| {
            s.bg(violet_btn.opacity(0.18)).text_color(ink)
        })
        .part_state(SelectPart::Option, State::Checked, move |s| {
            s.bg(violet_btn).text_color(rgb(0xffffff))
        })
        .part(SelectPart::Surface, move |s| {
            continuous(s, Grid::MENU_RADIUS)
                .p(menu_pad)
                .pr(menu_pad + scroll_track)
                .bg(menu_bg)
                .border_1()
                .border_color(border_rim)
                .shadow(floating_panel_shadows())
        });

    // SpinButton (`96px × 32px` standard Inspector numeric field): borderless `#1F2027` well, focus ring on active edit.
    theme.styles.spin_button = StyleSheet::default()
        .part(SpinButtonPart::Root, move |s| {
            s.bg(raised)
                .rounded(px(Grid::CONTROL_RADIUS))
                .border_0()
                .h(px(Grid::CONTROL_H))
                .overflow_hidden()
        })
        .part_state(SpinButtonPart::Root, State::Hovered, move |s| {
            s.bg(raised_hover)
        })
        .part(SpinButtonPart::Entry, move |s| {
            s.text_size(px(13.)).text_color(ink)
        });

    // TextField: borderless `#1F2027`, `1.5px` `#8B6CFF` ring only when focused (`studio.css:158-160`).
    theme.styles.text_field = StyleSheet::default()
        .part(TextFieldPart::Field, move |s| {
            s.bg(raised)
                .rounded(px(Grid::CONTROL_RADIUS))
                .border_1()
                .border_color(none)
        })
        .part_state(TextFieldPart::Field, State::Focused, move |s| {
            s.border_color(violet)
        });

    // Checkbox & Switch (`CreatorStudio` `#282A33` off track, `#7656FA` on track, crisp white knob).
    theme.styles.checkbox = StyleSheet::default()
        .part(TogglePart::Indicator, move |s| {
            s.rounded(px(5.)).bg(raised_hover).border_0()
        })
        .part_state(TogglePart::Indicator, State::Checked, move |s| {
            s.bg(violet_btn)
        });

    theme.styles.switch = StyleSheet::default()
        .part(TogglePart::Indicator, move |s| {
            s.rounded_full().bg(raised_hover).border_0()
        })
        .part_state(TogglePart::Indicator, State::Checked, move |s| {
            s.bg(violet_btn)
        })
        .part(TogglePart::Thumb, move |s| s.rounded_full().bg(rgb(0xffffff)));

    // Menus & Popovers: continuous `R=12` dark frost surface + subtle `rgba(255,255,255,0.06)` material rim.
    theme.styles.menu = StyleSheet::default()
        .part(MenuPart::Surface, move |s| {
            continuous(s, Grid::MENU_RADIUS)
                .bg(menu_bg)
                .border_1()
                .border_color(border_rim)
                .shadow(floating_panel_shadows())
        })
        .part(MenuPart::Item, move |s| {
            s.rounded(px(Grid::CONTROL_RADIUS)).h(px(32.))
        });

    theme.styles.popover = StyleSheet::default().part(PopoverPart::Surface, move |s| {
        continuous(s, Grid::MENU_RADIUS)
            .bg(menu_bg)
            .border_1()
            .border_color(border_rim)
            .shadow(floating_panel_shadows())
    });

    // Generic (elastic) switch and checkbox: derived from Parallax's bases with the inspector's
    // control height as the touch target and its label size, so every size and spring follows.
    let switch_metrics = SwitchMetrics::derive(SwitchBase {
        target: Grid::CONTROL_H,
        font: Grid::LABEL_FONT,
        ..SwitchBase::DEFAULT
    });
    theme.parts.elastic_switch = ElasticSwitchTokens {
        metrics: switch_metrics,
        tuning: SwitchTuning::derive(&switch_metrics),
    };
    let choice = ChoiceBase {
        target: Grid::CONTROL_H,
        font: Grid::LABEL_FONT,
        ..ChoiceBase::DEFAULT
    };
    let checkbox_metrics = CheckboxMetrics::derive(choice);
    theme.parts.elastic_checkbox = ElasticCheckboxTokens {
        metrics: checkbox_metrics,
        tuning: CheckboxTuning::derive(&checkbox_metrics),
    };
    theme
}

/// Built-in Parallax `BackdropMaterial` fallback tuned to Wubble's translucent frost optics.
pub fn frosted_backdrop(tint: Hsla, frost: f32, milk: f32) -> BackdropMaterial {
    BackdropMaterial::glass()
        .bezel(6.)
        .depth(6.)
        .frost(frost)
        .milk(milk)
        .saturation(1.65)
        .dispersion(0.)
        .shine(0.45)
        .soft(1.)
        .edge(0.35)
        .grain(0.03)
        .tint(tint)
        .fallback(rgb(ChromeColors::PANEL_BG).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_and_golden_ratio_metrics_table() {
        // Every layout token snaps cleanly to the 4px base lattice (zero odd-pixel outliers).
        let multiples_of_4 = [
            ("CSD_INSET", Grid::CSD_INSET),
            ("WINDOW_RADIUS", Grid::WINDOW_RADIUS),
            ("CHROME_MARGIN", Grid::CHROME_MARGIN),
            ("BAR_HEIGHT", Grid::BAR_HEIGHT),
            ("BAR_RADIUS", Grid::BAR_RADIUS),
            ("CONTROL_H", Grid::CONTROL_H),
            ("CONTROL_SM_H", Grid::CONTROL_SM_H),
            ("CONTROL_RADIUS", Grid::CONTROL_RADIUS),
            ("MENU_RADIUS", Grid::MENU_RADIUS),
            ("INSPECTOR_TOP", Grid::INSPECTOR_TOP),
            ("INSPECTOR_DEFAULT_W", Grid::INSPECTOR_DEFAULT_W),
            ("INSPECTOR_MIN_W", Grid::INSPECTOR_MIN_W),
            ("INSPECTOR_MAX_W", Grid::INSPECTOR_MAX_W),
            ("INSPECTOR_RADIUS", Grid::INSPECTOR_RADIUS),
            ("INSPECTOR_PAD", Grid::INSPECTOR_PAD),
            ("INSPECTOR_CTRL_W", Grid::INSPECTOR_CTRL_W),
            ("INSPECTOR_ROW_GAP", Grid::INSPECTOR_ROW_GAP),
            ("INSPECTOR_SECTION_GAP", Grid::INSPECTOR_SECTION_GAP),
            ("CANVAS_TOP_PAD", Grid::CANVAS_TOP_PAD),
            ("PAGE_GAP", Grid::PAGE_GAP),
        ];
        for (name, val) in multiples_of_4 {
            assert_eq!(
                val % Grid::U,
                0.0,
                "{name} ({val}px) must be an exact multiple of 4px"
            );
        }

        // Concentric corner law: R_inner = R_outer - inset.
        assert_eq!(concentric_radius(Grid::BAR_RADIUS, 8.0), Grid::CONTROL_RADIUS);
        assert_eq!(concentric_radius(Grid::CONTROL_RADIUS, 2.0), Grid::INNER_RADIUS);
        assert_eq!(concentric_radius(Grid::MENU_RADIUS, 4.0), Grid::CONTROL_RADIUS);

        // Golden ratio check on the 272px Inspector content column: (164 + 12 + 96 = 272), 164 / (96 + 6) ≈ φ.
        let inner_w = Grid::INSPECTOR_DEFAULT_W - Grid::INSPECTOR_PAD * 2.0;
        assert_eq!(inner_w, 272.0);
        let left_col = inner_w - 12.0 - Grid::INSPECTOR_CTRL_W;
        assert_eq!(left_col, 164.0);
        let ratio = left_col / (Grid::INSPECTOR_CTRL_W + 6.0);
        assert!(
            (ratio - 1.618).abs() < 0.02,
            "Inspector column split ratio {ratio:.3} must approximate golden ratio φ (1.618)"
        );
    }
}
