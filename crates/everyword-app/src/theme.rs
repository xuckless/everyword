//! everyword's design, as data: a 1:1 port of `the-wallpaper-project/src/everyword/design.ts`
//! (colours, the two glass materials, veils, icon rule, type, sizes, radii, layout), the glass shader
//! its CSS describes, and the Parallax theme every widget is restyled from.
//!
//! Lengths are logical px, alphas 0–1. Motion lives in `motion.rs`.

use parallax::gpui::{
    App, BoxShadow, CornerShape, CustomMaterial, FontWeight, Global, Hsla, ShaderId, Styled, hsla,
    point, px, relative, rgb, transparent_black,
};
use parallax::motion::Timing;
use parallax::platform::behaviour::Behaviour;
use parallax::widgets::checkbox::elastic::{CheckboxMetrics, CheckboxTuning, ElasticCheckboxTokens};
use parallax::widgets::choice_kit::ChoiceBase;
use parallax::widgets::switch::elastic::{ElasticSwitchTokens, SwitchBase, SwitchMetrics, SwitchTuning};
use parallax::widgets::text_field::TextFieldPart;
use parallax::widgets::{
    Appearance, ButtonGroupPart, ButtonPart, ButtonVariant, ControlSize, GlassTokens, Material, MaterialTokens,
    MenuOpen, MenuPart, PopoverPart, ScrollbarPart, SegmentedPart, SelectPart,
    ShadowTokens, SpinButtonPart, State, StateStyle, StyleSheet, Theme, TogglePart,
};

use crate::motion::{
    CLOSE_MS, EASE_IN, EASE_IN_OUT, EASE_OUT, HOVER_MS, KNOB_STRETCH, MOVE_MS, OPEN_MS, PANEL_IN_MS,
    POPOVER_SCALE, PRESS_MS,
};

/// `design.color`: `CreatorStudio`'s palette, plus the paper.
pub struct ChromeColors;

impl ChromeColors {
    /// The desk.
    pub const GROUND: u32 = 0x0b0c0f;
    /// Solid stand-in for menus when glass is off.
    pub const SURFACE: u32 = 0x15161b;
    pub const INK: u32 = 0xececf1;
    pub const INK2: u32 = 0xa0a1ac;
    /// Disabled only; too faint for labels on glass.
    pub const INK3: u32 = 0x686974;
    /// Caret, focus ring, selected-tile ring.
    pub const VIOLET: u32 = 0x8b6cff;
    /// Primary button, switch on.
    pub const VIOLET_BTN: u32 = 0x7656fa;
    pub const VIOLET_HOVER: u32 = 0x8466ff;
    /// Selected-tile fill.
    pub const VIOLET_ON: u32 = 0x241e3e;
    /// Saved, fits.
    pub const MINT: u32 = 0x5ed6a2;
    /// Does not fit.
    pub const AMBER: u32 = 0xf2b24c;
    /// Close, destructive.
    pub const CORAL: u32 = 0xff7b6b;
    pub const PAPER: u32 = 0xfcfcfa;
    pub const PAPER_INK: u32 = 0x111827;
    /// Headers, footers, captions.
    pub const PAPER_INK2: u32 = 0x4b5563;
    /// Table header, code block, callout.
    pub const PAPER_WELL: u32 = 0xf3f3ef;
    /// Table grid, rules, accent bars.
    pub const PAPER_RULE: u32 = 0xe0e0da;
    /// Spelling squiggle on paper (readable at 1px on the warm sheet).
    pub const PAPER_SPELL: u32 = 0xb4232f;
    /// Grammar squiggle on paper.
    pub const PAPER_GRAMMAR: u32 = 0x2563eb;
    /// Every figure placeholder stroke.
    pub const GHOST: u32 = 0x9a9ba5;
}

/// `design.size`, `design.radius`, `design.layout`, `design.type` and `design.icon`. Docked chrome: no
/// margin between the window, the bar and the panels.
pub struct Grid;

impl Grid {
    pub const U: f32 = 4.0;
    /// Inspector and floating controls.
    pub const CONTROL_H: f32 = 28.0;
    /// Bar controls.
    pub const CONTROL_BAR_H: f32 = 32.0;
    /// `6 + 32 + 6`.
    pub const BAR_HEIGHT: f32 = 44.0;
    pub const BAR_PAD: f32 = 6.0;
    pub const NAV_W: f32 = 164.0;
    pub const INSPECTOR_DEFAULT_W: f32 = 272.0;
    pub const INSPECTOR_MIN_W: f32 = 248.0;
    pub const INSPECTOR_MAX_W: f32 = 360.0;
    pub const INSPECTOR_PAD: f32 = 12.0;
    pub const INSPECTOR_ROW_GAP: f32 = 8.0;
    pub const INSPECTOR_SECTION_GAP: f32 = 20.0;
    pub const HUD_HEIGHT: f32 = 36.0;
    pub const TRAFFIC_DOT: f32 = 12.0;
    pub const SWATCH: f32 = 20.0;
    pub const SWITCH_W: f32 = 34.0;
    pub const SWITCH_H: f32 = 20.0;
    pub const SWITCH_KNOB: f32 = 16.0;
    pub const SLIDER_TRACK: f32 = 4.0;
    pub const SLIDER_KNOB: f32 = 14.0;

    /// Small radius, flat fill (Athas).
    pub const CONTROL_RADIUS: f32 = 7.0;
    /// Segmented thumb, inside a 2px-padded well.
    pub const INNER_RADIUS: f32 = 5.0;
    /// Continuous.
    pub const MENU_RADIUS: f32 = 12.0;
    /// Continuous: figure sheet, page counter.
    pub const FLOAT_RADIUS: f32 = 14.0;
    pub const PAPER_RADIUS: f32 = 2.0;

    /// Desk between the sheet and the glass, and between sheets.
    pub const PAGE_GUTTER: f32 = 24.0;
    pub const PAGE_GAP: f32 = Self::PAGE_GUTTER;
    /// Desk between the bar and page 1.
    pub const TOP_PAD: f32 = 20.0;
    pub const CANVAS_TOP_PAD: f32 = Self::BAR_HEIGHT + Self::TOP_PAD;
    /// Desk under the last page: room for the page counter.
    pub const CANVAS_BOTTOM_PAD: f32 = Self::HUD_HEIGHT + Self::PAGE_GUTTER * 2.0;
    /// A menu from its trigger, the selection bar from the selection.
    pub const FLOAT_GAP: f32 = 8.0;
    /// Fit may go below the 50% zoom step: on a narrow phone the page must fit the desk width
    /// instead of clipping its edges past the window (the canvas scrolls vertically only).
    pub const ZOOM_FIT_MIN: f32 = 0.25;
    pub const ZOOM_FIT_MAX: f32 = 1.6;
    pub const ZOOM_STEPS: [u16; 6] = [50, 75, 100, 125, 150, 200];

    pub const ICON: f32 = 16.0;
    pub const ICON_STROKE: f32 = 1.6;
    pub const TEXT_CAPTION: f32 = 11.0;
    pub const TEXT_SMALL: f32 = 12.0;
    /// Every control and row label; the document title in the bar (weight 500).
    pub const TEXT_LABEL: f32 = 13.0;

    /// `.row-ctl`: a labelled row's control column (`33u`).
    pub const ROW_CTL_W: f32 = 132.0;
    /// `.pair .stepper`: a stepper sharing a row with a select (`26u`).
    pub const PAIR_STEPPER_W: f32 = 104.0;
    /// `.staging`: the figure sheet's width (`86u`).
    pub const STAGING_W: f32 = 344.0;
    /// `.stepper button`: each − and + (`6u`), the design's smallest pointer target.
    pub const STEPPER_BUTTON_W: f32 = 24.0;
    /// The smallest hit box a button gets: WCAG 2.5.8's 24px minimum, which the stepper's buttons meet
    /// exactly. Every other control is a control height or more by its own size.
    pub const MIN_TARGET: f32 = Self::STEPPER_BUTTON_W;
    /// `.hud-zoom`: the zoom readout (`11u`).
    pub const HUD_ZOOM_W: f32 = 44.0;
    /// `.select-trigger`'s menu: never narrower than this.
    pub const MENU_MIN_W: f32 = 148.0;
    /// `.menu-list`: tallest a menu grows before it scrolls (`65u`).
    pub const MENU_MAX_H: f32 = 260.0;
    /// `@container (max-width: …)`: below this window width the bar shows icons without labels.
    /// Sized for the full labelled cluster (nine insert buttons plus undo/redo/export):
    /// at 1360px the labelled bar overlapped itself, which the headless overlap test caught.
    pub const BAR_LABELS_MIN_W: f32 = 1440.0;
    /// Below this window width the chrome is compact: both docked panels start shut (their bar
    /// buttons still open them) and the bar's overflow menu replaces the insert cluster.
    pub const COMPACT_MAX_W: f32 = 760.0;
    /// The smallest window: the OS is never allowed to shrink the app to an invisible 0×0.
    pub const WINDOW_MIN_W: f32 = 320.0;
    pub const WINDOW_MIN_H: f32 = 420.0;
    /// Control labels' line height, as a multiple of the font size. The widget ramp's 1.0 clips
    /// descenders (the tail of a small `g`) inside fixed-height menu and option rows.
    pub const TEXT_LINE_HEIGHT: f32 = 1.3;
    /// The navigator's page thumbnails keep `20px` of glass each side.
    pub const NAV_THUMB_INSET: f32 = 20.0;

    /// The client-side window frame (not part of the design, which lives inside a window).
    pub const CSD_INSET: f32 = 12.0;
    pub const WINDOW_RADIUS: f32 = 12.0;
}

/// The chrome's shape at a window width, as data: wide shows bar labels, medium shows icons only,
/// compact collapses the insert cluster into one overflow dropdown and starts both docked panels
/// shut (their bar buttons still open them by hand).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutMode {
    Compact,
    Medium,
    #[default]
    Wide,
}

impl LayoutMode {
    pub fn from_width(width: f32) -> Self {
        if width < Grid::COMPACT_MAX_W {
            Self::Compact
        } else if width < Grid::BAR_LABELS_MIN_W {
            Self::Medium
        } else {
            Self::Wide
        }
    }

    /// Bar labels (create actions read as words, not just icons).
    pub fn labels(self) -> bool {
        self == Self::Wide
    }

    /// The bar's insert/undo/export cluster collapses into a single overflow dropdown.
    pub fn bar_overflow(self) -> bool {
        self == Self::Compact
    }

    /// Docked panels open on entry: never on a phone-width window, where they would cover the page.
    pub fn panels_open_by_default(self) -> bool {
        self != Self::Compact
    }
}

/// `design.veil`: controls on glass are white at these alphas, so they hold their step over desk and
/// paper alike.
pub struct Veil;

impl Veil {
    pub const WELL: f32 = 0.08;
    pub const WELL_HOVER: f32 = 0.14;
    pub const THUMB: f32 = 0.16;
    pub const TRACK: f32 = 0.06;

    pub fn at(alpha: f32) -> Hsla {
        hsla(0., 0., 1., alpha)
    }
}

/// One of `design.glass`: `tint` at `alpha` laid over the backdrop blurred by `frost` and saturated by
/// `saturation`; `edge` is the alpha of the 1px light on the edge that faces the canvas, drawn in
/// `edge_rgb` (white on the dark desk, ink on the light one).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassSpec {
    pub tint: u32,
    pub alpha: f32,
    pub frost: f32,
    pub saturation: f32,
    pub edge: f32,
    pub edge_rgb: u32,
    pub fallback: u32,
}

/// Bar, navigator, inspector (dark desk).
pub const CHROME_GLASS: GlassSpec = GlassSpec {
    tint: 0x25262f,
    alpha: 0.84,
    frost: 40.,
    saturation: 1.7,
    edge: 0.08,
    edge_rgb: 0xffffff,
    fallback: 0x21222a,
};
/// Menus, selection bar, page counter, figure sheet. A little denser because it always sits on paper.
pub const FLOAT_GLASS: GlassSpec = GlassSpec {
    tint: 0x25262f,
    alpha: 0.88,
    frost: 36.,
    saturation: 1.7,
    edge: 0.1,
    edge_rgb: 0xffffff,
    fallback: 0x22232b,
};

/// The chrome through one appearance: every colour a piece of glass or a label is painted in, as one
/// row of data per appearance. Paper colours (`ChromeColors::PAPER*`) are the document's, not the
/// chrome's, and stay put in both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub ground: u32,
    pub ink: u32,
    pub ink2: u32,
    pub ink3: u32,
    pub violet: u32,
    pub violet_btn: u32,
    pub violet_hover: u32,
    pub violet_on: u32,
    pub mint: u32,
    pub amber: u32,
    pub coral: u32,
    /// The switch knob and slider knob: paper-light on the dark desk, white on the light one.
    pub knob: u32,
    /// Veils are white at these alphas on the dark desk, black on the light one.
    pub veil_lightness: f32,
    pub chrome_glass: GlassSpec,
    pub float_glass: GlassSpec,
}

impl Palette {
    pub const DARK: Palette = Palette {
        ground: ChromeColors::GROUND,
        ink: ChromeColors::INK,
        ink2: ChromeColors::INK2,
        ink3: ChromeColors::INK3,
        violet: ChromeColors::VIOLET,
        violet_btn: ChromeColors::VIOLET_BTN,
        violet_hover: ChromeColors::VIOLET_HOVER,
        violet_on: ChromeColors::VIOLET_ON,
        mint: ChromeColors::MINT,
        amber: ChromeColors::AMBER,
        coral: ChromeColors::CORAL,
        knob: ChromeColors::INK,
        veil_lightness: 1.,
        chrome_glass: CHROME_GLASS,
        float_glass: FLOAT_GLASS,
    };
    /// The light desk: white paper on a cool grey ground, glass tinted near-white at the same alphas,
    /// inks one step darker than the dark desk's (they must hold on light glass), status colours
    /// deepened until they read on white.
    pub const LIGHT: Palette = Palette {
        ground: 0xe7e8ee,
        ink: 0x1b1c24,
        ink2: 0x555763,
        ink3: 0x9a9cab,
        violet: 0x6d4aff,
        violet_btn: 0x6440ee,
        violet_hover: 0x7356f5,
        violet_on: 0xe2dcfb,
        mint: 0x0e8a5f,
        amber: 0xa96f0e,
        coral: 0xd94838,
        knob: 0xffffff,
        veil_lightness: 0.,
        chrome_glass: GlassSpec {
            tint: 0xf4f5f9,
            alpha: 0.82,
            frost: 40.,
            saturation: 1.6,
            edge: 0.1,
            edge_rgb: 0x14151c,
            fallback: 0xe9ebf1,
        },
        float_glass: GlassSpec {
            tint: 0xf4f5f9,
            alpha: 0.9,
            frost: 36.,
            saturation: 1.6,
            edge: 0.12,
            edge_rgb: 0x14151c,
            fallback: 0xeef0f5,
        },
    };

    /// A veil: `veil_lightness` at `alpha`.
    pub fn veil(self, alpha: f32) -> Hsla {
        hsla(0., 0., self.veil_lightness, alpha)
    }
    pub fn ink_h(self) -> Hsla {
        rgb(self.ink).into()
    }
    pub fn ink2_h(self) -> Hsla {
        rgb(self.ink2).into()
    }
    pub fn violet_h(self) -> Hsla {
        rgb(self.violet).into()
    }
}

/// Touch-density scale from the behaviour row: 1.0 for a pointer-primary device (36px target),
/// up to 1.25 for a phone's 44–48px. One formula, shared by the theme metrics and the shell's
/// layout math (selection-bar size), so the two never disagree.
pub fn touch_control_scale(behaviour: &Behaviour) -> f32 {
    (behaviour.min_touch_target.as_f32() / 36.).clamp(1.0, 1.25)
}

/// The inspector/menu control height at that scale.
pub fn control_height(behaviour: &Behaviour) -> f32 {
    Grid::CONTROL_H * touch_control_scale(behaviour)
}

pub fn palette_for(appearance: Appearance) -> Palette {
    match appearance {
        Appearance::Dark => Palette::DARK,
        Appearance::Light => Palette::LIGHT,
    }
}

/// The appearance the chrome is currently painted in, kept beside the theme so raw `div` chrome (which
/// the theme cannot reach) reads the same palette the widgets do.
#[derive(Clone, Copy)]
pub struct ChromeAppearance(pub Appearance);

impl Global for ChromeAppearance {}

/// The palette for the current appearance; the dark desk until startup records one.
pub fn palette(cx: &App) -> Palette {
    cx.try_global::<ChromeAppearance>().map_or(Palette::DARK, |a| palette_for(a.0))
}

/// A glass edge light as a colour: `spec.edge_rgb` at `spec.edge` alpha.
pub fn edge_color(spec: GlassSpec) -> Hsla {
    #[allow(clippy::useless_conversion)]
    { rgb(spec.edge_rgb).opacity(spec.edge).into() }
}

/// The behaviour row `launch` resolved, kept so a window can rebuild the theme when the OS flips
/// light/dark (`Theme::sync_system_appearance` takes no `cx` in its build closure).
#[derive(Clone, Copy)]
pub struct LaunchBehaviour(pub Behaviour);

impl Global for LaunchBehaviour {}

/// An appearance forced at startup (`EVERYWORD_APPEARANCE`): when set, windows do not sync to the
/// OS appearance (which a `set_window_appearance` call cannot override off macOS anyway).
#[derive(Clone, Copy)]
pub struct ForcedAppearance(pub Option<Appearance>);

impl Global for ForcedAppearance {}

/// A drop shadow as `(y, blur, alpha)` of black.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSpec {
    pub y: f32,
    pub blur: f32,
    pub alpha: f32,
}

impl ShadowSpec {
    pub fn shadow(self) -> BoxShadow {
        BoxShadow {
            color: hsla(0., 0., 0., self.alpha),
            offset: point(px(0.), px(self.y)),
            blur_radius: px(self.blur),
            spread_radius: px(0.),
            inset: false,
        }
    }
}

/// Floating glass.
pub const FLOAT_SHADOW: ShadowSpec = ShadowSpec { y: 12., blur: 32., alpha: 0.4 };
/// Paper.
pub const SHEET_SHADOW: ShadowSpec = ShadowSpec { y: 1., blur: 3., alpha: 0.3 };

/// One tight contact shadow (1px down, 2px blur): the layered wide-blur pair stepped visibly
/// on white paper — concentric banding rings around every pill and menu. A single short
/// shadow reads as a clean edge lift with no bands.
pub const FLOAT_SHADOWS: [ShadowSpec; 1] = [ShadowSpec { y: 1., blur: 2., alpha: 0.32 }];
/// The layered pair as `BoxShadow`s for one paint.
pub fn float_shadows() -> Vec<BoxShadow> {
    FLOAT_SHADOWS.iter().map(|s| s.shadow()).collect()
}

/// Paper sheets, the same layering closer in.
pub const SHEET_SHADOWS: [ShadowSpec; 2] = [
    ShadowSpec { y: 1., blur: 2., alpha: 0.35 },
    ShadowSpec { y: 8., blur: 24., alpha: 0.28 },
];
/// The 1px white edge-light on a sheet's top edge: on the near-black desk it is what separates
/// paper-white from glass-dark at the page's top corners (the shadow alone falls on black).
pub const SHEET_EDGE_ALPHA: f32 = 0.08;

/// Where glass carries its 1px edge light: docked glass on the edge that faces the canvas,
/// floating glass all round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassEdge {
    Bottom,
    Right,
    Left,
    All,
}

/// The registered glass shader (`None` where the renderer cannot draw it).
#[derive(Clone, Copy, Default)]
pub struct RegisteredShaders {
    pub glass: Option<ShaderId>,
}

impl Global for RegisteredShaders {}

/// The design's glass, as its stylesheet draws it: `backdrop-filter: blur(frost) saturate(saturation)`
/// under `background: rgb(tint / alpha)`. Nothing else: no refraction, rim or grain.
/// `params[0]` is the tint (sRGB) and its alpha, `params[1].xy` the frost and saturation.
pub const GLASS_WGSL: &str = "// material prelude 1
fn material(i: MaterialInput) -> vec4<f32> {
    let tint = i.params[0];
    let look = i.params[1];
    let seen = backdrop(i.local, look.x);
    let grey = vec3<f32>(dot(seen, vec3<f32>(0.2126, 0.7152, 0.0722)));
    let vivid = clamp(mix(grey, seen, look.y), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(mix(vivid, tint.rgb, tint.a), 1.0);
}
";

/// Registers the glass shader once at startup.
pub fn register_shaders(cx: &mut App) {
    let glass = cx
        .register_material_shader(GLASS_WGSL)
        .inspect_err(|err| log::warn!("glass shader unavailable, drawing the solid fallback: {err}"))
        .ok();
    cx.set_global(RegisteredShaders { glass });
}

/// Lays `spec`'s glass on `el` with its edge light on `edge`. Where the shader cannot draw, the glass is
/// its solid `fallback`.
pub fn glass<S: Styled>(el: S, cx: &App, spec: GlassSpec, edge: GlassEdge) -> S {
    let fallback: Hsla = rgb(spec.fallback).into();
    let light = rgb(spec.edge_rgb).opacity(spec.edge);
    let el = match cx.try_global::<RegisteredShaders>().and_then(|s| s.glass) {
        Some(shader) => {
            let tint = rgb(spec.tint);
            el.backdrop(
                CustomMaterial::new(shader, fallback)
                    .reach(spec.frost)
                    .param(0, [tint.r, tint.g, tint.b, spec.alpha])
                    .param(1, [spec.frost, spec.saturation, 0., 0.]),
            )
        }
        None => el.bg(fallback),
    };
    match edge {
        GlassEdge::Bottom => el.border_b_1(),
        GlassEdge::Right => el.border_r_1(),
        GlassEdge::Left => el.border_l_1(),
        GlassEdge::All => el.border_1(),
    }
    .border_color(light)
}

/// Floating glass: continuous corners of `radius`, the float material, its edge all round and its
/// shadow (`ui.tsx`'s `Float`).
pub fn float_glass<S: Styled>(el: S, cx: &App, radius: f32) -> S {
    glass(continuous(el, radius), cx, palette(cx).float_glass, GlassEdge::All)
        .shadow(float_shadows())
}

/// iOS / `CreatorStudio` continuous corners.
pub fn continuous<S: Styled>(el: S, radius_px: f32) -> S {
    el.rounded(px(radius_px)).corner_shape(CornerShape::Continuous)
}

/// The everyword theme: every Parallax widget restyled from the data above. Controls on glass are
/// white veils, never fixed greys; violet appears only on a selected tile, the primary button, the
/// caret, the focus ring and the text selection.
pub fn everyword_theme(behaviour: &Behaviour, appearance: Appearance) -> Theme {
    let mut theme = Theme::neutral(appearance, behaviour);
    let pal = palette_for(appearance);
    let float_glass = pal.float_glass;

    // Touch-primary devices (phones: 44–48px behaviour targets vs a pointer's 36) get larger
    // inspector/menu/stepper rows and minimum targets; the bar's Medium controls stay put
    // (the bar is a fixed 44px), so the scale caps there. Pointer devices are unchanged.
    let touch_scale = touch_control_scale(behaviour);
    let ctl_h = control_height(behaviour);

    let ink: Hsla = rgb(pal.ink).into();
    let ink_2: Hsla = rgb(pal.ink2).into();
    let ink_3: Hsla = rgb(pal.ink3).into();
    let violet: Hsla = rgb(pal.violet).into();
    let violet_btn: Hsla = rgb(pal.violet_btn).into();
    let violet_hover: Hsla = rgb(pal.violet_hover).into();
    let violet_on: Hsla = rgb(pal.violet_on).into();
    let (well, well_hover, thumb, track) =
        (pal.veil(Veil::WELL), pal.veil(Veil::WELL_HOVER), pal.veil(Veil::THUMB), pal.veil(Veil::TRACK));
    let none = transparent_black();

    let c = &mut theme.colors;
    c.background = rgb(pal.ground).into();
    c.surface = rgb(float_glass.fallback).into();
    c.surface_foreground = ink;
    c.foreground = ink;
    c.muted = well;
    c.muted_foreground = ink_2;
    c.border = edge_color(float_glass);
    c.input = thumb;
    c.primary = violet_btn;
    c.primary_hover = violet_hover;
    c.primary_active = violet_btn;
    c.primary_foreground = ink;
    c.secondary = thumb;
    c.secondary_hover = well_hover;
    c.secondary_active = well_hover;
    c.secondary_foreground = ink;
    c.accent = well;
    c.accent_foreground = ink;
    c.danger = rgb(pal.coral).into();
    c.ring = violet;
    c.selection = violet.opacity(0.28);
    c.shadow = hsla(0., 0., 0., FLOAT_SHADOW.alpha);

    // Sizes: Small is the inspector's 28px control, Medium the bar's 32px.
    let s = &mut theme.size;
    s.min_touch_target = px((Grid::MIN_TARGET * touch_scale).min(Grid::CONTROL_BAR_H));
    s.border_width = px(0.);
    // One hairline, hugging the control (offset 0 below): a 2px ring floating 2px out read as a
    // thick violet frame leaking onto neighbouring buttons.
    s.focus_ring_width = px(1.);
    s.overlay_offset = px(Grid::FLOAT_GAP);
    s.overlay_margin = px(Grid::FLOAT_GAP);
    s.overlay_padding = px(Grid::U);
    s.list_max_height = px(Grid::MENU_MAX_H);
    for (size, height) in [(ControlSize::Small, ctl_h), (ControlSize::Medium, Grid::CONTROL_BAR_H)] {
        let mut m = s.control(size);
        m.height = px(height);
        m.padding_x = px(Grid::U * 2.5);
        m.gap = px(Grid::U * 1.5);
        m.icon_size = px(Grid::ICON);
        s.controls[size as usize] = m;
    }
    s.nav.segmented_height = px(ctl_h);
    s.nav.segmented_inset = px(2.);

    theme.radius.sm = px(Grid::INNER_RADIUS);
    theme.radius.md = px(Grid::CONTROL_RADIUS);
    theme.radius.lg = px(Grid::MENU_RADIUS);

    let t = &mut theme.text;
    t.caption.size = px(Grid::TEXT_CAPTION);
    t.label_small.size = px(Grid::TEXT_SMALL);
    t.label.size = px(Grid::TEXT_LABEL);
    t.body_small.size = px(Grid::TEXT_SMALL);
    t.body.size = px(Grid::TEXT_LABEL);
    t.title.size = px(Grid::TEXT_LABEL);
    t.display.size = px(Grid::TEXT_LABEL);
    // The ramp's control-label line height is exactly the font size, which clips descenders
    // (a small `g`'s tail) in fixed-height rows; give every control role room to breathe.
    for role in [&mut t.caption, &mut t.label_small, &mut t.label, &mut t.body_small, &mut t.body] {
        role.line_height = Grid::TEXT_LINE_HEIGHT;
    }
    t.caption_small.line_height = Grid::TEXT_LINE_HEIGHT;
    t.label_large.line_height = Grid::TEXT_LINE_HEIGHT;

    theme.shadow = ShadowTokens::elevations(theme.colors.shadow);

    // Motion: CreatorStudio's curves and timings; exits 20% shorter than entrances.
    let ms = |ms: u64, curve| Timing::new(std::time::Duration::from_millis(ms), curve).into();
    let m = &mut theme.motion;
    m.open = ms(OPEN_MS, EASE_OUT);
    m.close = ms(CLOSE_MS, EASE_IN);
    m.hover = ms(HOVER_MS, EASE_OUT);
    m.toggle = ms(MOVE_MS, EASE_IN_OUT);
    m.fast_spatial = ms(PRESS_MS, EASE_OUT);
    m.indicator = ms(MOVE_MS, EASE_IN_OUT);
    m.sheet = ms(PANEL_IN_MS, EASE_OUT);
    m.dialog = Some(ms(OPEN_MS, EASE_OUT));
    theme.parts.menu_open = MenuOpen::FromAnchor { start_scale: POPOVER_SCALE };
    theme.parts.stepper.enabled = false;
    theme.parts.pill.enabled = false;
    theme.parts.ring.width = Some(px(1.));
    theme.parts.ring.offset = px(0.);

    // Menus, popovers and sheets are floating glass; the segmented thumb is a veil that stretches as
    // it travels.
    let mut materials = MaterialTokens::solid(&theme.colors);
    materials.glass = GlassTokens::NEUTRAL;
    materials.glass.morph = true;
    materials.glass.stretch = KNOB_STRETCH;
    materials.control = Material::Solid(thumb);
    theme.material = materials;

    // `.btn`: Primary, Secondary (the design's `well`) and Ghost; `on` is `selected`.
    theme.styles.button = theme
        .styles
        .button
        .all(move |s| {
            s.part(ButtonPart::Surface, move |s| {
                s.rounded(px(Grid::CONTROL_RADIUS))
                    .border_0()
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(Grid::TEXT_LABEL))
            })
            .part_state(ButtonPart::Surface, State::Disabled, move |s| s.text_color(ink_3))
            // `design.icon`: ink-2 at rest, ink on hover and when on, ink-3 disabled. Never violet.
            .part(ButtonPart::Icon, move |s| s.text_color(ink_2))
            .part_state(ButtonPart::Icon, State::Hovered, move |s| s.text_color(ink))
            .part_state(ButtonPart::Icon, State::Selected, move |s| s.text_color(ink))
            .part_state(ButtonPart::Icon, State::Disabled, move |s| s.text_color(ink_3))
        })
        .variant(ButtonVariant::Primary, move |s| {
            s.part(ButtonPart::Surface, move |s| s.bg(violet_btn).text_color(ink).font_weight(FontWeight::MEDIUM))
                .part_state(ButtonPart::Surface, State::Hovered, move |s| s.bg(violet_hover))
                // Not in the design (its Place never disables): ink-3 needs a well, not violet, to be read.
                .part_state(ButtonPart::Surface, State::Disabled, move |s| s.bg(well).text_color(ink_3))
                .part(ButtonPart::Icon, move |s| s.text_color(ink))
        })
        .variant(ButtonVariant::Secondary, move |s| {
            s.part(ButtonPart::Surface, move |s| s.bg(well).text_color(ink))
                .part_state(ButtonPart::Surface, State::Hovered, move |s| s.bg(well_hover))
                // Opaque while keyboard-focused: the ring's spread shadow is a full violet rect
                // behind the button and shows through translucent fills (see text fields).
                .part_state(ButtonPart::Surface, State::FocusVisible, move |s| s.bg(rgb(float_glass.fallback)))
                .part_state(ButtonPart::Surface, State::Selected, move |s| {
                    s.bg(violet_on).border_1().border_color(violet)
                })
        })
        .variant(ButtonVariant::Ghost, move |s| {
            s.part(ButtonPart::Surface, move |s| s.bg(none).text_color(ink))
                .part_state(ButtonPart::Surface, State::Hovered, move |s| s.bg(well))
                .part_state(ButtonPart::Surface, State::Selected, move |s| s.bg(thumb))
                // Opaque while keyboard-focused (ring shadow fill-through, as on Secondary).
                .part_state(ButtonPart::Surface, State::FocusVisible, move |s| s.bg(rgb(float_glass.fallback)))
        });

    // `.seg`: a 2px-padded track veil, a thumb veil that slides and stretches, ink-2 labels that turn ink.
    theme.styles.segmented = StyleSheet::default()
        .part(SegmentedPart::Track, move |s| s.bg(track).rounded(px(Grid::CONTROL_RADIUS)).border_0())
        .part(SegmentedPart::Thumb, move |s| s.bg(thumb).rounded(px(Grid::INNER_RADIUS)))
        .part(SegmentedPart::Segment, move |s| s.px(px(Grid::U * 2.5)))
        .part(SegmentedPart::Label, move |s| {
            s.text_size(px(Grid::TEXT_LABEL)).font_weight(FontWeight::NORMAL).text_color(ink_2)
        })
        .part_state(SegmentedPart::Label, State::Selected, move |s| s.text_color(ink))
        .part(SegmentedPart::Icon, move |s| s.text_color(ink_2))
        .part_state(SegmentedPart::Icon, State::Selected, move |s| s.text_color(ink));

    // A joined row of toggles (`ui::toggles`): the `.seg` track holding ghost buttons, each one that is on
    // lit as the thumb. The track's height is the buttons' hit boxes; their focus-ring borders inset the
    // surfaces as the track's padding insets the thumb.
    let ring = theme.size.focus_ring_width;
    let joined = move |s: StateStyle| s.rounded(px(Grid::INNER_RADIUS));
    theme.styles.button_group = StyleSheet::default()
        .part(ButtonGroupPart::Root, move |s| s.bg(track).rounded(px(Grid::CONTROL_RADIUS)).gap(px(0.)).p(px(0.)))
        .part(ButtonGroupPart::Item, move |s| joined(s).w_full().h(px(ctl_h) - ring * 2.).min_h(px(0.)))
        .part_state(ButtonGroupPart::Item, State::Pressed, joined)
        .part_state(ButtonGroupPart::Item, State::Selected, joined);

    // `.select-trigger` and `.menu`: a well that opens floating glass from the trigger; rows are 28px,
    // hover a veil, the chosen one marked by a check, never a fill.
    theme.styles.scrollbar = theme
        .styles
        .scrollbar
        .part(ScrollbarPart::Track, move |s| s.bg(none))
        .part(ScrollbarPart::Thumb, move |s| s.bg(thumb).rounded(px(Grid::INNER_RADIUS)));
    let menu_pad = px(Grid::U);
    theme.styles.select = StyleSheet::default()
        .part(SelectPart::Trigger, move |s| {
            s.bg(well)
                .rounded(px(Grid::CONTROL_RADIUS))
                .border_0()
                .h(px(ctl_h))
                .pl(px(Grid::U * 2.5))
                .pr(px(Grid::U * 1.5))
                .text_color(ink)
                .text_size(px(Grid::TEXT_LABEL))
        })
        .part_state(SelectPart::Trigger, State::Hovered, move |s| s.bg(well_hover))
        // Opaque while keyboard-focused (ring shadow fill-through, as on buttons).
        .part_state(SelectPart::Trigger, State::FocusVisible, move |s| s.bg(rgb(float_glass.fallback)))
        .part(SelectPart::Option, move |s| {
            s.w_full()
                .h(px(ctl_h))
                .px(px(Grid::U * 2.))
                .rounded(px(Grid::CONTROL_RADIUS))
                .line_height(relative(Grid::TEXT_LINE_HEIGHT))
        })
        .part_state(SelectPart::Option, State::Selected, move |s| s.bg(well_hover).text_color(ink))
        .part_state(SelectPart::Option, State::Checked, move |s| s.text_color(ink))
        .part(SelectPart::Surface, move |s| {
            continuous(s, Grid::MENU_RADIUS)
                .p(menu_pad)
                .min_w(px(Grid::MENU_MIN_W))
                .bg(rgb(float_glass.fallback))
                .border_1()
                .border_color(edge_color(float_glass))
                .shadow(float_shadows())
        });

    // `.stepper`: − value + in one well; the value is typed into the middle. A button's outer box adds
    // the focus ring's width on each side to its surface, so the surface is the column less the ring:
    // the hit box then fills the column exactly, inside the well's height, clear of the value.
    // The stepper column scales with the touch target: a 30px minimum inside a 24px column
    // overflowed the −/+ buttons into the value and out of the well.
    let stepper = px(Grid::STEPPER_BUTTON_W * touch_scale);
    let ring = theme.size.focus_ring_width;
    theme.styles.spin_button = StyleSheet::default()
        .part(SpinButtonPart::Root, move |s| {
            s.relative()
                .justify_between()
                .bg(well)
                .rounded(px(Grid::CONTROL_RADIUS))
                .h(px(ctl_h))
                .gap(px(0.))
                .overflow_hidden()
        })
        .part(SpinButtonPart::Entry, move |s| {
            s.absolute().top_0().bottom_0().left(stepper).right(stepper).min_w(px(0.)).flex().items_center().text_center()
        })
        .part(SpinButtonPart::Stepper, move |s| {
            s.w(stepper - ring * 2.)
                .min_w(px(0.))
                .h(px(ctl_h) - ring * 2.)
                .min_h(px(0.))
                .px(px(0.))
                .bg(none)
                .text_color(ink_2)
        })
        .part_state(SpinButtonPart::Stepper, State::Hovered, move |s| s.bg(none).text_color(ink))
        .part_state(SpinButtonPart::Stepper, State::Disabled, move |s| s.text_color(ink_3));

    // `.doc-title`, the design's one text field: bare at rest, a well under the pointer, a violet
    // inset ring while focused. A stepper's value is one too, centred between its buttons.
    theme.styles.text_field = StyleSheet::default()
        .part(TextFieldPart::Field, move |s| {
            // A control's height, not the theme's taller field: a stepper's value fits its well.
            // At rest a well (the find fields, a stepper's value); the title overrides geometry
            // only and takes the same well — a faint box that reads as the name's home in the bar.
            s.bg(well)
                .rounded(px(Grid::INNER_RADIUS))
                .border_1()
                .border_color(none)
                .px(px(2.))
                .py(px(0.))
                .min_h(px(ctl_h))
        })
        // Text colours live here, in the per-appearance theme — never captured into a field at
        // construction, where a stale palette once drew dark ink on dark glass unreadably.
        .part(TextFieldPart::Input, move |s| {
            s.text_size(px(Grid::TEXT_LABEL))
                .line_height(relative(Grid::TEXT_LINE_HEIGHT))
                .text_color(ink)
        })
        // A placeholder is a hint, but it must still read: ink-2, never the ramp's faint muted.
        .part(TextFieldPart::Placeholder, move |s| s.text_color(ink_2))
        // Selected text in a field (a stepper's value on focus, a find query) highlights with a
        // quiet veil, never a solid violet fill lighting up the whole box — the thin violet
        // focus ring already says the field is active.
        .part(TextFieldPart::Selection, move |s| s.bg(thumb))
        .part_state(TextFieldPart::Field, State::Hovered, move |s| s.bg(well_hover))
        // Focus is one very thin violet line: the 1px ring hugging the field (parts.ring,
        // offset 0). No coloured border here — stacking border + ring made the thick frame
        // that leaked onto neighbouring buttons. The fill must be OPAQUE: the ring is a spread
        // box-shadow, a full violet rect behind the field, and any translucent fill lets it
        // light the whole box violet (the bug this fixes).
        .part_state(TextFieldPart::Field, State::Focused, move |s| s.bg(rgb(float_glass.fallback)));

    theme.styles.checkbox = StyleSheet::default()
        .part(TogglePart::Indicator, move |s| s.rounded(px(Grid::INNER_RADIUS)).bg(thumb).border_0())
        .part_state(TogglePart::Indicator, State::Checked, move |s| s.bg(violet_btn));
    theme.styles.switch = StyleSheet::default()
        .part(TogglePart::Indicator, move |s| s.rounded_full().bg(thumb).border_0())
        .part_state(TogglePart::Indicator, State::Checked, move |s| s.bg(violet_btn))
        .part(TogglePart::Thumb, move |s| s.rounded_full().bg(rgb(pal.knob)));

    let menu_surface = move |s: StateStyle| {
        continuous(s, Grid::MENU_RADIUS)
            .bg(rgb(float_glass.fallback))
            .border_1()
            .border_color(edge_color(float_glass))
            .shadow(float_shadows())
    };
    theme.styles.menu = StyleSheet::default()
        .part(MenuPart::Surface, menu_surface)
        .part(MenuPart::Item, move |s| {
            s.rounded(px(Grid::CONTROL_RADIUS))
                .h(px(ctl_h))
                .line_height(relative(Grid::TEXT_LINE_HEIGHT))
        });
    theme.styles.popover = StyleSheet::default().part(PopoverPart::Surface, menu_surface);

    // `.toggle`: 34 × 20 with a 16px knob that stretches as it travels; off is the thumb veil, on the
    // primary violet. The off track is a veil, as the design draws it, so the contrast floor is the
    // knob's (ink on either track), not the track's.
    let switch_base = SwitchBase {
        target: Grid::CONTROL_H,
        font: Grid::TEXT_LABEL,
        stretch_max: KNOB_STRETCH,
        settle_time: MOVE_MS as f32 / 1000.,
        contrast: 1.,
        ..SwitchBase::DEFAULT
    };
    let mut switch_metrics = SwitchMetrics::derive(switch_base);
    switch_metrics.track_w = Grid::SWITCH_W;
    switch_metrics.track_h = Grid::SWITCH_H;
    switch_metrics.inset = (Grid::SWITCH_H - Grid::SWITCH_KNOB) / 2.;
    switch_metrics.press_w = Grid::SWITCH_KNOB * (1. + KNOB_STRETCH);
    switch_metrics.font = Grid::TEXT_LABEL;
    theme.parts.elastic_switch =
        ElasticSwitchTokens { metrics: switch_metrics, tuning: SwitchTuning::derive(&switch_metrics) };
    let checkbox_metrics =
        CheckboxMetrics::derive(ChoiceBase { target: Grid::CONTROL_H, font: Grid::TEXT_LABEL, ..ChoiceBase::DEFAULT });
    theme.parts.elastic_checkbox =
        ElasticCheckboxTokens { metrics: checkbox_metrics, tuning: CheckboxTuning::derive(&checkbox_metrics) };
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_are_one_row_per_appearance() {
        // (appearance, veil lightness, ground is the desk's own colour)
        for (appearance, lightness) in [(Appearance::Dark, 1.), (Appearance::Light, 0.)] {
            let pal = palette_for(appearance);
            assert_eq!(pal.veil_lightness, lightness, "{appearance:?} veils");
            assert_eq!(pal.ground, match appearance {
                Appearance::Dark => ChromeColors::GROUND,
                _ => pal.ground,
            });
            // Light inks must be dark enough to read on the light glass fallback, and vice versa:
            // the ink is on the opposite side of mid-grey from the ground in both appearances.
            let ink_luma = (pal.ink >> 16 & 0xff) as i32;
            let ground_luma = (pal.ground >> 16 & 0xff) as i32;
            assert!((ink_luma - ground_luma).abs() > 100, "{appearance:?} ink/ground contrast");
        }
        assert_ne!(Palette::DARK.ink, Palette::LIGHT.ink);
        assert_ne!(Palette::DARK.float_glass.fallback, Palette::LIGHT.float_glass.fallback);
    }

    #[test]
    fn chrome_paddings_sit_on_the_4px_unit() {
        // `everyword.css`: every chrome length is a multiple of the 4px unit or the design's 2px inset.
        for (name, v) in [
            ("CONTROL_H", Grid::CONTROL_H),
            ("CONTROL_BAR_H", Grid::CONTROL_BAR_H),
            ("BAR_HEIGHT", Grid::BAR_HEIGHT),
            ("NAV_W", Grid::NAV_W),
            ("INSPECTOR_DEFAULT_W", Grid::INSPECTOR_DEFAULT_W),
            ("INSPECTOR_MIN_W", Grid::INSPECTOR_MIN_W),
            ("INSPECTOR_MAX_W", Grid::INSPECTOR_MAX_W),
            ("INSPECTOR_PAD", Grid::INSPECTOR_PAD),
            ("INSPECTOR_ROW_GAP", Grid::INSPECTOR_ROW_GAP),
            ("INSPECTOR_SECTION_GAP", Grid::INSPECTOR_SECTION_GAP),
            ("HUD_HEIGHT", Grid::HUD_HEIGHT),
            ("PAGE_GUTTER", Grid::PAGE_GUTTER),
            ("TOP_PAD", Grid::TOP_PAD),
            ("FLOAT_GAP", Grid::FLOAT_GAP),
            ("ROW_CTL_W", Grid::ROW_CTL_W),
            ("STAGING_W", Grid::STAGING_W),
        ] {
            assert_eq!(v % Grid::U, 0.0, "{name} ({v}px) is a multiple of the 4px unit");
        }
        // The bar is its pad, a bar control and its pad; the segmented thumb is concentric in its 2px well.
        assert_eq!(Grid::BAR_PAD * 2. + Grid::CONTROL_BAR_H, Grid::BAR_HEIGHT);
        assert_eq!(Grid::CONTROL_RADIUS - 2., Grid::INNER_RADIUS);
        assert_eq!(Grid::SWITCH_H - Grid::SWITCH_KNOB, 4.);
    }

    #[test]
    fn layout_modes_follow_the_window_width_table() {
        // (width, mode, labels, bar overflow, panels open by default)
        for (width, mode, labels, overflow, panels) in [
            (320., LayoutMode::Compact, false, true, false),
            (759., LayoutMode::Compact, false, true, false),
            (760., LayoutMode::Medium, false, false, true),
            (1119., LayoutMode::Medium, false, false, true),
            (1120., LayoutMode::Medium, false, false, true),
            (1439., LayoutMode::Medium, false, false, true),
            (1440., LayoutMode::Wide, true, false, true),
            (1920., LayoutMode::Wide, true, false, true),
        ] {
            let got = LayoutMode::from_width(width);
            assert_eq!(got, mode, "{width}px mode");
            assert_eq!(got.labels(), labels, "{width}px labels");
            assert_eq!(got.bar_overflow(), overflow, "{width}px overflow");
            assert_eq!(got.panels_open_by_default(), panels, "{width}px panels");
        }
    }
}
