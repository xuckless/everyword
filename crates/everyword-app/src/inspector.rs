//! `everyword` Floating Inspector & Predictable Figure Staging Sheet.
//!
//! Built on the verified `EveryAI CreatorStudio` (`Athas`) + `Wubble` design system:
//! - Strict `4px` spatial lattice + Golden-Ratio (`φ ≈ 1.618`) two-column alignment (`164 + 12 + 96 = 272px`)
//! - Borderless `#1F2027` / `#282A33` controls with concentric inner radii (`R_inner = R_outer - inset`)
//! - Zero eyebrows, pills, tags, fake chevrons, or redundant copy
//! - Full 20-law motion integration: `0.97` press scale, `28%` indicator stretch, `12ms` row stagger,
//!   `0.95` trigger-origin popovers with `20%` shorter exits, clipped disclosure masks, and `Presence` tab overlap.


use everyword_core::{
    AutoNumbering, BAND_FIELDS, BlockKind, EditGroup, FitOutcome, ImageStagingEvent, ImageStagingState, ImageVisualKind,
    NumberingFormat, PageSetup, StyleDef, StyleId, TemplateKind, TextAlign, check_image_fit,
};
use parallax::gpui::{
    Anchor, AnyElement, App, ClickEvent, FontWeight as GpuiFontWeight, Hsla, MouseButton,
    MouseDownEvent, MouseUpEvent, SharedString, Window, div, prelude::*, px, rgb,
};
use parallax::motion::{
    AnimateExt as _, Chain as _, ImplicitExt as _, LayoutExt as _, Presence,
};
use parallax::widgets::{
    ActiveTheme as _, Button, ButtonVariant, Checkbox, CheckboxState, ColorPicker, ControlSize, Disclosure, Popover,
    ScrollView, ScrollbarMode, Scrollbars, SegmentItem, SegmentedControl, Select, SpinButton, Switch,
};

use crate::editor::map_weight;
use crate::icons::{IconGlyph, vector_icon};
use crate::motion::{
    PRESS_SCALE,
    rail_edges, move_transition, overlap_enter_effects, overlap_exit_effects, staggered_row_effects,
};
use crate::theme::{
    ChromeColors, Grid, apply_frost_glass, concentric_radius, continuous, floating_panel_shadows,
};
use crate::{EditorShell, FormatTab, InspectorMode};

/// Curated editorial ink swatches shown inside the Color popover.
const TEXT_COLOR_SWATCHES: [u32; 8] = [
    0x111827, // Deep archival ink
    0x374151, // Graphite
    0x7656fa, // Studio violet
    0x2563eb, // Cobalt
    0x0f766e, // Verdigris
    0xb45309, // Ochre
    0xbe123c, // Carmine
    0x15803d, // Pine
];

/// Text highlight choices in the Typography section: none, then marker colours readable under ink.
const HIGHLIGHT_SWATCHES: [Option<u32>; 5] =
    [None, Some(0xfef08a), Some(0xbbf7d0), Some(0xbfdbfe), Some(0xfbcfe8)];

const PREFIX_PRESETS: [(&str, &str); 4] = [
    ("Q", ". "),
    ("Step ", ": "),
    ("Note ", " · "),
    ("Section ", ": "),
];

const FORMAT_CYCLE: [(NumberingFormat, &str); 4] = [
    (NumberingFormat::Decimal, "1, 2, 3"),
    (NumberingFormat::UpperAlpha, "A, B, C"),
    (NumberingFormat::LowerAlpha, "a, b, c"),
    (NumberingFormat::UpperRoman, "I, II, III"),
];

fn hover_cell(id: SharedString, tint: Hsla, window: &mut Window, cx: &mut App) -> parallax::gpui::Stateful<parallax::gpui::Div> {
    let hover = window.use_keyed_state(SharedString::from(format!("{id}-hover")), cx, |_, _| false);
    let progress = window.animated(
        SharedString::from(format!("{id}-hover-fill")),
        if *hover.read(cx) { 1.0_f32 } else { 0.0 },
        move_transition(), cx,
    );
    // Expand the painted surface while keeping the pointer hit area stationary.
    let inset = 5. * (1. - progress);
    div()
        .id(id)
        .relative()
        .child(
            div().absolute()
                .left(px(inset)).right(px(inset))
                .top(px(inset * 0.5)).bottom(px(inset * 0.5))
                .rounded(px(Grid::CONTROL_RADIUS))
                .bg(tint.opacity(progress.clamp(0., 1.))),
        )
        .on_hover(move |inside, _, cx| {
            hover.update(cx, |value, cx| {
                *value = *inside;
                cx.notify();
            });
        })
}

/// Law #4 (`Scale to 0.97 on press`): tactile pressable wrapper tracked per element ID.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pressable_cell(
    id: SharedString,
    a11y_label: impl Into<SharedString>,
    height_px: f32,
    radius_px: f32,
    is_selected: bool,
    window: &mut Window,
    cx: &mut App,
    child: AnyElement,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let held_state = window.use_keyed_state(
        SharedString::from(format!("{id}-held")),
        cx,
        |_, _| false,
    );
    let is_held = *held_state.read(cx);
    let scale = window.animated(
        SharedString::from(format!("{id}-scale")),
        if is_held { PRESS_SCALE } else { 1.0_f32 },
        move_transition(),
        cx,
    );

    let hover_bg: Hsla = rgb(ChromeColors::CONTROL_HOVER).into();
    let active_bg: Hsla = rgb(ChromeColors::PURPLE_SURFACE).into();
    let active_ring: Hsla = rgb(ChromeColors::PURPLE).into();
    let press_h = height_px * scale;
    let press_inset = (height_px - press_h) * 0.5;

    let h_down = held_state.clone();
    let h_up = held_state.clone();

    hover_cell(id, hover_bg, window, cx)
        .role(parallax::gpui::Role::Button)
        .aria_label(a11y_label.into())
        .rounded(px(radius_px))
        .flex_1()
        .h(px(height_px))
        .py(px(press_inset))
        .px(px(press_inset))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            h_down.update(cx, |v, cx| {
                *v = true;
                cx.notify();
            });
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            h_up.update(cx, |v, cx| {
                *v = false;
                cx.notify();
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            held_state.update(cx, |v, cx| {
                *v = false;
                cx.notify();
            });
        })
        .on_click(on_click)
        .child(
            div()
                .size_full()
                .rounded(px(radius_px))
                .flex()
                .items_center()
                .justify_center()
                .when(is_selected, |d| {
                    d.bg(active_bg)
                        .border_1()
                        .border_color(active_ring)
                        .text_color(rgb(ChromeColors::FOREGROUND))
                })

                .child(child),
        )
        .into_any_element()
}

/// Borderless `CreatorStudio` (`Athas`) action/toggle strip (`h = 32px`, `R = 8px` outer,
/// `2px` inset → `R = 6px` concentric inner cells, `0.97` press scale, zero corner bleed).
pub(crate) fn action_strip<const N: usize>(
    id_prefix: &'static str,
    active: [bool; N],
    labels: [&'static str; N],
    contents: [AnyElement; N],
    window: &mut Window,
    cx: &mut App,
    on_pick: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> parallax::gpui::Div {
    let inset = 2.0_f32;
    let inner_r = concentric_radius(Grid::CONTROL_RADIUS, inset);
    let cell_h = Grid::CONTROL_H - inset * 2.0;

    let mut row = div()
        .w_full()
        .h(px(Grid::CONTROL_H))
        .p(px(inset))
        .gap(px(2.))
        .rounded(px(Grid::CONTROL_RADIUS))
        .bg(rgb(ChromeColors::CONTROL_BG))
        .flex()
        .flex_row()
        .items_center();

    for (idx, ((is_on, a11y), child)) in active
        .into_iter()
        .zip(labels)
        .zip(contents)
        .enumerate()
    {
        let cb = on_pick.clone();
        let cell_id = SharedString::from(format!("{id_prefix}-{idx}"));
        row = row.child(pressable_cell(
            cell_id,
            a11y,
            cell_h,
            inner_r,
            is_on,
            window,
            cx,
            child,
            move |_, window, cx| cb(idx, window, cx),
        ));
    }
    row
}

/// Keep the highlight on a fixed horizontal rail, including during interrupted transitions.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sliding_rail<const N: usize>(
    rail_id: &'static str,
    selected_idx: Option<usize>,
    total_width_px: f32,
    labels: [&'static str; N],
    contents: [AnyElement; N],
    window: &mut Window,
    cx: &mut App,
    on_pick: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> parallax::gpui::Div {
    let inset = 2.0_f32;
    let inner_r = concentric_radius(Grid::CONTROL_RADIUS, inset);
    let inner_w = (total_width_px - inset * 2.0).max(16.0);
    let seg_w = inner_w / (N.max(1) as f32);
    let seg_h = Grid::CONTROL_H - inset * 2.0;

    let target_pos = selected_idx.unwrap_or(0) as f32;
    let anim_pos = window.animated(
        SharedString::from(format!("{rail_id}-pos")),
        target_pos,
        cx.theme().motion.indicator.clone(),
        cx,
    );
    let mut container = div()
        .relative()
        .w(px(total_width_px))
        .h(px(Grid::CONTROL_H))
        .p(px(inset))
        .rounded(px(Grid::CONTROL_RADIUS))
        .bg(rgb(ChromeColors::CONTROL_BG))
        .flex()
        .flex_row()
        .items_center();

    if selected_idx.is_some() {
        let (left, right) = rail_edges(anim_pos, target_pos, N);
        container = container.child(
            div()
                .id(SharedString::from(format!("{rail_id}-shared-ind")))
                .absolute()
                .left(px(inset + left * seg_w))
                .top(px(inset))
                .w(px((right - left) * seg_w))
                .h(px(seg_h))
                .rounded(px(inner_r))
                .bg(rgb(ChromeColors::PURPLE_SURFACE))
                .border_1()
                .border_color(rgb(ChromeColors::PURPLE)),
        );
    }

    for (idx, (a11y, child)) in labels.into_iter().zip(contents).enumerate() {
        let cb = on_pick.clone();
        let hover_bg: Hsla = rgb(ChromeColors::CONTROL_HOVER).opacity(0.55).into();
        let is_sel = selected_idx == Some(idx);
        let cell_id = SharedString::from(format!("{rail_id}-item-{idx}"));

        let held_state = window.use_keyed_state(
            SharedString::from(format!("{cell_id}-held")),
            cx,
            |_, _| false,
        );
        let is_held = *held_state.read(cx);
        let scale = window.animated(
            SharedString::from(format!("{cell_id}-sc")),
            if is_held { PRESS_SCALE } else { 1.0_f32 },
            move_transition(),
            cx,
        );
        let pad_v = (seg_h * (1.0 - scale)) * 0.5;
        let hd = held_state.clone();
        let hu = held_state.clone();

        container = container.child(
            hover_cell(cell_id, if is_sel { hover_bg.opacity(0.) } else { hover_bg }, window, cx)
                .role(parallax::gpui::Role::Button)
                .aria_label(a11y)
                .relative()
                .flex_1()
                .h_full()
                .py(px(pad_v))
                .rounded(px(inner_r))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()

                .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                    hd.update(cx, |v, cx| {
                        *v = true;
                        cx.notify();
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                    hu.update(cx, |v, cx| {
                        *v = false;
                        cx.notify();
                    });
                })
                .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                    held_state.update(cx, |v, cx| {
                        *v = false;
                        cx.notify();
                    });
                })
                .on_click(move |_: &ClickEvent, window, cx| cb(idx, window, cx))
                .child(child),
        );
    }

    container
}

/// `CreatorStudio` square tile selector (replaces pills & tags everywhere).
fn square_tile(
    id: SharedString,
    label: &'static str,
    hint: Option<&'static str>,
    is_on: bool,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let held = window.use_keyed_state(
        SharedString::from(format!("{id}-held")),
        cx,
        |_, _| false,
    );
    let is_held = *held.read(cx);
    let scale = window.animated(
        SharedString::from(format!("{id}-scale")),
        if is_held { PRESS_SCALE } else { 1.0_f32 },
        move_transition(),
        cx,
    );
    let pad = 8.0 * scale;
    let hd = held.clone();
    let hu = held.clone();

    div()
        .id(id)
        .role(parallax::gpui::Role::Button)
        .aria_label(label)
        .flex_1()
        .min_w(px(0.))
        .p(px(pad))
        .rounded(px(Grid::CONTROL_RADIUS))
        .cursor_pointer()
        .bg(if is_on {
            rgb(ChromeColors::PURPLE_SURFACE)
        } else {
            rgb(ChromeColors::CONTROL_BG)
        })
        .border_1()
        .border_color(if is_on {
            rgb(ChromeColors::PURPLE).into()
        } else {
            Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.0,
            }
        })
        .when(!is_on, |d| {
            d.hover(|s| s.bg(rgb(ChromeColors::CONTROL_HOVER)))
        })
        .flex()
        .flex_col()
        .gap(px(2.))
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            hd.update(cx, |v, cx| {
                *v = true;
                cx.notify();
            });
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            hu.update(cx, |v, cx| {
                *v = false;
                cx.notify();
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            held.update(cx, |v, cx| {
                *v = false;
                cx.notify();
            });
        })
        .on_click(on_click)
        .child(
            div()
                .text_size(px(12.))
                .font_weight(GpuiFontWeight::MEDIUM)
                .text_color(rgb(ChromeColors::FOREGROUND))
                .child(label),
        )
        .when_some(hint, |d, h| {
            d.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(ChromeColors::DIM_FG))
                    .child(h),
            )
        })
        .into_any_element()
}

pub fn render_inspector_sidebar(
    mode: InspectorMode,
    view_entity: parallax::gpui::Entity<EditorShell>,
    inner_width_px: f32,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
) -> AnyElement {
    let mode_key = match mode {
        InspectorMode::Format => "inspector-mode-format",
        InspectorMode::Document => "inspector-mode-document",
    };

    // Law #16 (`Overlap old & new states`): switching Format <-> Document cross-dissolves in place.
    Presence::new("inspector-root-presence", div().relative().w_full())
        .entering(overlap_enter_effects())
        .exiting(overlap_exit_effects())
        .child(mode_key, move |window, cx_app| match mode {
            InspectorMode::Format => render_format_inspector(
                view_entity.clone(),
                inner_width_px,
                border,
                muted_fg,
                fg,
                window,
                cx_app,
            ),
            InspectorMode::Document => render_document_inspector(
                view_entity.clone(),
                inner_width_px,
                border,
                muted_fg,
                fg,
                window,
                cx_app,
            ),
        })
        .into_any_element()
}

fn render_format_inspector(
    view: parallax::gpui::Entity<EditorShell>,
    inner_width_px: f32,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (
        active_style,
        preview_family,
        all_styles,
        selected_id,
        fonts,
        tab,
    ) = {
        let shell = view.read(cx);
        let active_style = shell
            .document
            .styles
            .get(&shell.selected_style)
            .cloned()
            .unwrap_or_else(|| {
                everyword_core::StyleSet::default_presets()
                    .get(&StyleId::new("body"))
                    .cloned()
                    .unwrap_or_else(StyleDef::body)
            });
        let preview_family = shell.fonts.family_for(&active_style.font_family);
        let all_styles: Vec<StyleDef> = shell
            .document
            .styles
            .ordered_styles()
            .into_iter()
            .cloned()
            .collect();
        (
            active_style,
            preview_family,
            all_styles,
            shell.selected_style.clone(),
            shell.fonts.clone(),
            shell.format_tab,
        )
    };
    let preview_weight = map_weight(active_style.font_weight);
    let preview_size = px(active_style.font_size_pt.clamp(13.0, 18.0));
    let preview_italic = active_style.italic;
    let preview_name = active_style.name.clone();
    let can_delete = !active_style.built_in;
    let view_drawer = view.clone();
    let view_tabs = view.clone();

    // Single-surface continuous-corner Style Preview Trigger (zero nested mismatched radii!).
    let style_card_trigger = Button::new("paragraph-style-drawer-btn")
        .w_full()
        .h(px(48.))
        .variant(ButtonVariant::Secondary)
        .accessibility_label("Choose paragraph style")
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(preview_family)
                        .font_weight(preview_weight)
                        .when(preview_italic, |d| d.italic())
                        .text_size(preview_size)
                        .text_color(fg)
                        .child(preview_name),
                )
                .child(vector_icon(IconGlyph::ChevronDown, 16., muted_fg)),
        );

    let style_drawer = Popover::new("paragraph-style-popover")
        .w_full()
        .anchor(Anchor::TopLeft)
        .accessibility_label("Paragraph Styles")
        .trigger(style_card_trigger)
        .content(move |_popover_state, window, cx_pop| {
            let pop_entity = cx_pop.entity().clone();
            let view_create = view_drawer.clone();
            let view_del = view_drawer.clone();
            let pop_create = pop_entity.clone();
            let pop_del = pop_entity.clone();

            let theme = cx_pop.theme();
            let primary = theme.colors.primary;
            let on_primary = theme.colors.primary_foreground;
            let max_height = theme.size.list_max_height;
            let list_height = px(all_styles.len() as f32 * 36.).min(max_height);
            let gutter = theme.lists.scrollbar_thumb_active + theme.lists.scrollbar_inset * 2.;
            div()
                .w(px(inner_width_px))
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(GpuiFontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child("Styles"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("drawer-new-style")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Primary)
                                        .accessibility_label("Create new paragraph style")
                                        .child("New")
                                        .on_click(move |_: &ClickEvent, window, cx| {
                                            view_create.update(cx, |s, cx| {
                                                s.create_custom_style_from_selection(window, cx);
                                            });
                                            pop_create.update(cx, |p, cx| p.dismiss(window, cx));
                                        }),
                                )
                                .when(can_delete, |r| {
                                    r.child(
                                        Button::new("drawer-del-style")
                                            .size(ControlSize::Small)
                                            .variant(ButtonVariant::Ghost)
                                            .accessibility_label("Delete custom style")
                                            .child("Delete")
                                            .on_click(move |_: &ClickEvent, window, cx| {
                                                view_del.update(cx, |s, cx| {
                                                    s.delete_selected_custom_style(window, cx);
                                                });
                                                pop_del.update(cx, |p, cx| p.dismiss(window, cx));
                                            }),
                                    )
                                }),
                        ),
                )
                .child(
                    ScrollView::new("paragraph-style-list")
                        .w_full()
                        .h(list_height)
                        .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
                        .accessibility_label("Paragraph style options")
                        .child(div().w_full().pr(gutter).children(all_styles.into_iter().map(|st| {
                            let id = st.id.clone();
                            let is_cur = id == selected_id;
                            let fam = fonts.family_for(&st.font_family);
                            let wt = map_weight(st.font_weight);
                            let sz = px(st.font_size_pt.clamp(12.0, 17.0));
                            let view_pick = view_drawer.clone();
                            let pop_pick = pop_entity.clone();
                            let row_id = SharedString::from(format!("drawer-style-{}", id.as_str()));

                            hover_cell(row_id, primary.opacity(if is_cur { 0. } else { 0.18 }), window, cx_pop)
                                .role(parallax::gpui::Role::Button)
                                .aria_label(st.name.clone())
                                .w_full()
                                .h(px(36.))
                                .px(px(12.))
                                .rounded(px(Grid::CONTROL_RADIUS))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .when(is_cur, |d| {
                                    d.bg(primary)
                                })

                                .on_click(move |_: &ClickEvent, window, cx| {
                                    view_pick.update(cx, |s, cx| {
                                        s.select_and_apply_style(id.clone(), window, cx);
                                    });
                                    pop_pick.update(cx, |p, cx| p.dismiss(window, cx));
                                })
                                .child(
                                    div()
                                        .font_family(fam)
                                        .font_weight(wt)
                                        .when(st.italic, |d| d.italic())
                                        .flex_1().min_w_0().truncate()
                                        .line_height(parallax::gpui::relative(1.5))
                                        .text_size(sz)
                                        .text_color(if is_cur { on_primary } else { fg })
                                        .child(st.name),
                                )
                                .when(is_cur, |d| {
                                    d.child(vector_icon(
                                        IconGlyph::Check,
                                        14.,
                                        on_primary,
                                    ))
                                })
                        }))),
                )
        });

    let tab_key = match tab {
        FormatTab::Style => "fmt-tab-style",
        FormatTab::Layout => "fmt-tab-layout",
        FormatTab::More => "fmt-tab-more",
    };
    let view_body = view.clone();
    let _ = window;
    let _ = cx;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_SECTION_GAP))
        // 1. Style Preview Selector (`48px = 12u`)
        .child(style_drawer)
        // 2. 3-way SegmentedControl (`Style | Layout | More`, `36px = 9u`, 28% glass stretch)
        .child(
            SegmentedControl::new("format-inspector-tabs")
                .w_full()
                .segments(
                    FormatTab::ALL
                        .iter()
                        .map(|(_, label)| SegmentItem::new(*label)),
                )
                .selected(Some(tab.index()))
                .accessibility_label("Format inspector tabs")
                .on_change(move |index, _, cx| {
                    view_tabs.update(cx, |this, cx| {
                        this.format_tab = FormatTab::from_index(index);
                        cx.notify();
                    });
                }),
        )
        // 3. Law #16 (`Overlap old & new states`): cross-dissolving tab body
        .child(
            Presence::new("format-tab-presence", div().relative().w_full())
                .entering(overlap_enter_effects())
                .exiting(overlap_exit_effects())
                .child(tab_key, move |win, cx_app| {
                    let cur_style = {
                        let s = view_body.read(cx_app);
                        s.document
                            .styles
                            .get(&s.selected_style)
                            .cloned()
                            .unwrap_or_else(StyleDef::body)
                    };
                    match tab {
                        FormatTab::Style => render_style_tab(
                            view_body.clone(),
                            &cur_style,
                            inner_width_px,
                            border,
                            muted_fg,
                            fg,
                            win,
                            cx_app,
                        ),
                        FormatTab::Layout => render_layout_tab(
                            view_body.clone(),
                            &cur_style,
                            border,
                            muted_fg,
                            fg,
                            win,
                            cx_app,
                        ),
                        FormatTab::More => render_more_tab(
                            view_body.clone(),
                            &cur_style,
                            border,
                            muted_fg,
                            fg,
                            cx_app,
                        ),
                    }
                }),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_style_tab(
    view: parallax::gpui::Entity<EditorShell>,
    active_style: &StyleDef,
    inner_width_px: f32,
    _border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (
        active_fmt,
        cur_align,
        serif_family,
        spacing_disclosure,
        font_family_select,
        font_face_select,
        font_size_spin,
        char_style_select,
        color_picker_state,
        line_height_spin,
        space_before_spin,
        space_after_spin,
        list_kind_select,
    ) = {
        let shell = view.read(cx);
        (
            shell.effective_typing_format(),
            shell.document.effective_align(shell.sel_head.block_idx),
            shell.fonts.serif.clone(),
            shell.spacing_disclosure,
            shell.font_family_select.clone(),
            shell.font_face_select.clone(),
            shell.font_size_spin.clone(),
            shell.char_style_select.clone(),
            shell.color_picker_state.clone(),
            shell.line_height_spin.clone(),
            shell.space_before_spin.clone(),
            shell.space_after_spin.clone(),
            shell.list_kind_select.clone(),
        )
    };
    let bold_on = active_fmt.has(everyword_core::FormatFlag::Bold);
    let italic_on = active_fmt.has(everyword_core::FormatFlag::Italic);
    let underline_on = active_fmt.has(everyword_core::FormatFlag::Underline);
    let strike_on = active_fmt.has(everyword_core::FormatFlag::Strikethrough);
    let code_on = active_fmt.has(everyword_core::FormatFlag::InlineCode);

    let cur_color_hex = active_fmt.text_rgb.unwrap_or(active_style.text_rgb);
    let align_index = match cur_align {
        TextAlign::Left => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
        TextAlign::Justify => 3,
    };

    let view_bius = view.clone();
    let view_gear = view.clone();
    let view_align = view.clone();
    let view_indent = view.clone();
    let view_spacing_disc = view.clone();
    let view_dropcap = view.clone();
    let view_prefix = view.clone();
    let view_numfmt = view.clone();
    let style_id = active_style.id.clone();

    // Advanced character options (`32 × 32` square button, zero tags)
    let gear_popover = Popover::new("char-gear-popover")
        .anchor(Anchor::TopRight)
        .accessibility_label("Advanced character options")
        .trigger(
            Button::new("char-gear-btn")
                .w(px(Grid::CONTROL_H))
                .h(px(Grid::CONTROL_H))
                .variant(if code_on {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .accessibility_label("Advanced character options")
                .child(vector_icon(
                    IconGlyph::Sliders,
                    15.,
                    if code_on { rgb(0xffffff).into() } else { fg },
                )),
        )
        .content(move |_, _, cx_pop| {
            let pop_entity = cx_pop.entity().clone();
            let v1 = view_gear.clone();
            let v2 = view_gear.clone();
            let v3 = view_gear.clone();
            let p1 = pop_entity.clone();
            let p2 = pop_entity.clone();
            let p3 = pop_entity.clone();

            div()
                .w(px(216.))
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    Button::new("gear-inline-code")
                        .w_full()
                        .size(ControlSize::Small)
                        .variant(if code_on {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .accessibility_label("Toggle inline code")
                        .child("Inline code")
                        .on_click(move |_: &ClickEvent, window, cx| {
                            v1.update(cx, |s, cx| {
                                s.toggle_format_on_active(
                                    everyword_core::FormatFlag::InlineCode,
                                    window,
                                    cx,
                                );
                            });
                            p1.update(cx, |p, cx| p.dismiss(window, cx));
                        }),
                )
                .child(
                    Button::new("gear-clear-overrides")
                        .w_full()
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .accessibility_label("Clear character formatting overrides")
                        .child("Clear overrides")
                        .on_click(move |_: &ClickEvent, window, cx| {
                            v2.update(cx, |s, cx| s.clear_character_overrides(window, cx));
                            p2.update(cx, |p, cx| p.dismiss(window, cx));
                        }),
                )
                .child(
                    Button::new("gear-redefine-style")
                        .w_full()
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Update paragraph style from current selection")
                        .child("Redefine style from selection")
                        .on_click(move |_: &ClickEvent, window, cx| {
                            v3.update(cx, |s, cx| s.redefine_style_from_cursor(window, cx));
                            p3.update(cx, |p, cx| p.dismiss(window, cx));
                        }),
                )
        });

    // Clean concentric `96 × 32` Color well trigger (aligned with every right-column control!)
    let color_popover = Popover::new("text-color-popover")
        .anchor(Anchor::TopRight)
        .accessibility_label("Choose text color")
        .trigger(
            Button::new("text-color-well-btn")
                .w(px(Grid::INSPECTOR_CTRL_W))
                .h(px(Grid::CONTROL_H))
                .variant(ButtonVariant::Secondary)
                .accessibility_label("Text color")
                .child(
                    div()
                        .w_full()
                        .h(px(20.))
                        .rounded(px(5.))
                        .bg(rgb(cur_color_hex))
                        .border_1()
                        .border_color(Hsla {
                            h: 0.0,
                            s: 0.0,
                            l: 1.0,
                            a: 0.16,
                        }),
                ),
        )
        .content(move |_, _, _| {
            div().w(px(248.)).p(px(8.)).child(
                ColorPicker::new(&color_picker_state)
                    .accessibility_label("Text color")
                    .swatches(TEXT_COLOR_SWATCHES.into_iter().map(|h| rgb(h).into())),
            )
        });

    let bius_strip = action_strip(
        "inline-bius",
        [bold_on, italic_on, underline_on, strike_on],
        ["Bold", "Italic", "Underline", "Strikethrough"],
        [
            div()
                .font_weight(GpuiFontWeight::BOLD)
                .text_size(px(13.))
                .child("B")
                .into_any_element(),
            div()
                .font_family(serif_family)
                .italic()
                .text_size(px(13.))
                .child("I")
                .into_any_element(),
            div()
                .underline()
                .text_size(px(13.))
                .child("U")
                .into_any_element(),
            div()
                .line_through()
                .text_size(px(13.))
                .child("S")
                .into_any_element(),
        ],
        window,
        cx,
        move |idx, window, cx| {
            let flag = match idx {
                0 => everyword_core::FormatFlag::Bold,
                1 => everyword_core::FormatFlag::Italic,
                2 => everyword_core::FormatFlag::Underline,
                _ => everyword_core::FormatFlag::Strikethrough,
            };
            view_bius.update(cx, |s, cx| {
                s.toggle_format_on_active(flag, window, cx);
            });
        },
    );

    let align_rail = sliding_rail(
        "paragraph-align",
        Some(align_index),
        inner_width_px,
        ["Align Left", "Align Center", "Align Right", "Justify"],
        [
            vector_icon(IconGlyph::AlignLeft, 15., fg).into_any_element(),
            vector_icon(IconGlyph::AlignCenter, 15., fg).into_any_element(),
            vector_icon(IconGlyph::AlignRight, 15., fg).into_any_element(),
            vector_icon(IconGlyph::AlignJustify, 15., fg).into_any_element(),
        ],
        window,
        cx,
        move |idx, window, cx| {
            let target = match idx {
                1 => TextAlign::Center,
                2 => TextAlign::Right,
                3 => TextAlign::Justify,
                _ => TextAlign::Left,
            };
            view_align.update(cx, |s, cx| {
                s.apply_paragraph_align(target, window, cx);
            });
        },
    );

    let indent_strip = action_strip(
        "paragraph-indent",
        [false, false],
        ["Decrease Indent", "Increase Indent"],
        [
            vector_icon(IconGlyph::Outdent, 15., fg).into_any_element(),
            vector_icon(IconGlyph::Indent, 15., fg).into_any_element(),
        ],
        window,
        cx,
        move |idx, window, cx| {
            view_indent.update(cx, |s, cx| {
                s.adjust_paragraph_indent(if idx == 0 { -1 } else { 1 }, window, cx);
            });
        },
    );

    let spacing_open = spacing_disclosure == Disclosure::Expanded;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_SECTION_GAP))
        // ── Section 1: Typography (stagger 0ms) ────────────────────────────
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Typography", fg))
                .child(
                    Select::new("inspector-font-family", &font_family_select)
                        .w_full()
                        .size(ControlSize::Medium)
                        .label("Font Family")
                        .accessibility_id("inspector-font-family"),
                )
                // Golden-ratio split row: `flex_1` Weight + `12px` gap + `96px` Point Size
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            div().flex_1().min_w(px(0.)).child(
                                Select::new("inspector-font-face", &font_face_select)
                                    .w_full()
                                    .size(ControlSize::Medium)
                                    .label("Font Face")
                                    .accessibility_id("inspector-font-face"),
                            ),
                        )
                        .child(
                            div()
                                .w(px(Grid::INSPECTOR_CTRL_W))
                                .flex_shrink_0()
                                .child(
                                    SpinButton::new("inspector-font-size", &font_size_spin)
                                        .w_full()
                                        .accessibility_label("Font size in points"),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(bius_strip))
                        .child(gear_popover),
                )
                .child(grid_control_row(
                    "Emphasis",
                    muted_fg,
                    Select::new("inspector-char-style", &char_style_select)
                        .w_full()
                        .size(ControlSize::Medium)
                        .label("Character Style")
                        .accessibility_id("inspector-char-style")
                        .into_any_element(),
                ))
                .child(grid_control_row("Color", muted_fg, color_popover.into_any_element()))
                .child(grid_control_row(
                    "Highlight",
                    muted_fg,
                    div()
                        .flex()
                        .gap(px(4.))
                        .children(HIGHLIGHT_SWATCHES.into_iter().enumerate().map(|(i, swatch)| {
                            let view = view.clone();
                            let on = active_fmt.highlight_rgb == swatch;
                            div()
                                .id(("highlight-swatch", i))
                                .role(parallax::gpui::accesskit::Role::Button)
                                .aria_label(match swatch {
                                    None => "No highlight",
                                    Some(_) => "Highlight color",
                                })
                                .size(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .border_1()
                                .border_color(if on { rgb(ChromeColors::PURPLE) } else { rgb(ChromeColors::BORDER) })
                                .bg(rgb(swatch.unwrap_or(ChromeColors::CONTROL_BG)))
                                .when(swatch.is_none(), |d| d.text_size(px(10.)).text_color(fg).child("∅"))
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    view.update(cx, |s, cx| {
                                        s.apply_char_format(EditGroup::Discrete, window, cx, |f| {
                                            f.highlight_rgb = swatch;
                                        });
                                    });
                                })
                        }))
                        .into_any_element(),
                ))
                .animate("sec-typo")
                .add_effects(staggered_row_effects(0)),
        )
        // ── Section 2: Alignment & Indent (stagger 12ms) ───────────────────
        .child(
            div()
                .id("paragraph-align-group")
                .w_full()
                .role(parallax::gpui::Role::Group)
                .aria_label("Paragraph alignment")
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Alignment", fg))
                .child(align_rail)
                .child(indent_strip),
        )
        // ── Section 3: Spacing (Law #17 Clipped Mask Reveal, stagger 60ms) ─
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(
                    div()
                        .id("inspector-spacing-header")
                        .role(parallax::gpui::Role::Button)
                        .aria_label("Toggle spacing section")
                        .w_full()
                        .h(px(24.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(move |_: &ClickEvent, _, cx| {
                            view_spacing_disc.update(cx, |s, cx| {
                                s.spacing_disclosure = match s.spacing_disclosure {
                                    Disclosure::Expanded => Disclosure::Collapsed,
                                    Disclosure::Collapsed | Disclosure::Off => Disclosure::Expanded,
                                };
                                cx.notify();
                            });
                        })
                        .child(section_label("Spacing", fg))
                        .child(vector_icon(
                            if spacing_open {
                                IconGlyph::Minus
                            } else {
                                IconGlyph::Plus
                            },
                            14.,
                            muted_fg,
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .when(spacing_open, |d| {
                            d.flex()
                                .flex_col()
                                .gap(px(Grid::INSPECTOR_ROW_GAP))
                                .child(spin_labeled_row(
                                    "Line height",
                                    "spin-line-height",
                                    &line_height_spin,
                                    muted_fg,
                                ))
                                .child(spin_labeled_row(
                                    "Space before",
                                    "spin-space-before",
                                    &space_before_spin,
                                    muted_fg,
                                ))
                                .child(spin_labeled_row(
                                    "Space after",
                                    "spin-space-after",
                                    &space_after_spin,
                                    muted_fg,
                                ))
                        })
                        .animate_size("spacing-clip-mask", move_transition()),
                )
                .animate("sec-spacing")
                .add_effects(staggered_row_effects(2)),
        )
        // ── Section 4: Lists & Drop Cap (stagger 90ms, zero badges/pills) ──
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Lists", fg))
                .child(grid_control_row(
                    "List format",
                    muted_fg,
                    Select::new("inspector-list-kind", &list_kind_select)
                        .w_full()
                        .menu_width(px(200.))
                        .size(ControlSize::Medium)
                        .label("Bullets and Lists")
                        .accessibility_id("inspector-list-kind")
                        .into_any_element(),
                ))
                .when_some(active_style.numbering.clone(), |col, rule| {
                    let fmt_label = FORMAT_CYCLE
                        .iter()
                        .find(|(f, _)| *f == rule.format)
                        .map_or("1, 2, 3", |(_, l)| *l);
                    let id_p = style_id.clone();
                    let id_f = style_id.clone();
                    col.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Button::new("cycle-auto-prefix")
                                    .flex_1()
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .accessibility_label("Cycle auto-number prefix")
                                    .child(rule.format_label(1))
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        view_prefix.update(cx, |this, cx| {
                                            this.mutate_style(&id_p, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    let i = PREFIX_PRESETS
                                                        .iter()
                                                        .position(|(p, _)| *p == num.prefix)
                                                        .unwrap_or(0);
                                                    let (p, s) =
                                                        PREFIX_PRESETS[(i + 1) % PREFIX_PRESETS.len()];
                                                    num.prefix = p.to_string();
                                                    num.suffix = s.to_string();
                                                }
                                            });
                                        });
                                    }),
                            )
                            .child(
                                Button::new("cycle-auto-fmt")
                                    .w(px(Grid::INSPECTOR_CTRL_W))
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .accessibility_label("Cycle numbering format")
                                    .child(fmt_label)
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        view_numfmt.update(cx, |this, cx| {
                                            this.mutate_style(&id_f, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    let i = FORMAT_CYCLE
                                                        .iter()
                                                        .position(|(f, _)| *f == num.format)
                                                        .unwrap_or(0);
                                                    num.format =
                                                        FORMAT_CYCLE[(i + 1) % FORMAT_CYCLE.len()].0;
                                                }
                                            });
                                        });
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .h(px(Grid::CONTROL_H))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(13.)).text_color(muted_fg).child("Drop Cap"))
                        .child(
                            Checkbox::new("inspector-drop-cap")
                                .state(if active_style.drop_cap {
                                    CheckboxState::Checked
                                } else {
                                    CheckboxState::Unchecked
                                })
                                .accessibility_label("Drop Cap")
                                .on_change({
                                    let id = active_style.id.clone();
                                    move |next, _, window, cx| {
                                        view_dropcap.update(cx, |s, cx| {
                                            s.mutate_style(&id, window, cx, |def| {
                                                def.drop_cap = next == CheckboxState::Checked;
                                            });
                                        });
                                    }
                                }),
                        ),
                )
                .animate("sec-lists")
                .add_effects(staggered_row_effects(3)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_layout_tab(
    view: parallax::gpui::Entity<EditorShell>,
    _active_style: &StyleDef,
    _border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (cur_kind, indent_pt_spin, padding_pt_spin, page_setup) = {
        let shell = view.read(cx);
        let cur_idx = shell.sel_head.block_idx;
        (
            shell.document.blocks.get(cur_idx).map(|b| b.kind.clone()),
            shell.indent_pt_spin.clone(),
            shell.padding_pt_spin.clone(),
            shell.document.page_setup,
        )
    };
    let view_hdr = view.clone();
    let view_ln = view.clone();
    let view_tbl = view.clone();
    let view_img = view;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_SECTION_GAP))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Indents", fg))
                .child(spin_labeled_row(
                    "First indent",
                    "spin-style-indent",
                    &indent_pt_spin,
                    muted_fg,
                ))
                .child(spin_labeled_row(
                    "Block inset",
                    "spin-block-padding",
                    &padding_pt_spin,
                    muted_fg,
                ))
                .animate("lay-indents")
                .add_effects(staggered_row_effects(0)),
        )
        // Contextual Table Controls
        .when_some(
            match &cur_kind {
                Some(BlockKind::Table(tbl)) => Some(tbl.clone()),
                _ => None,
            },
            |col, tbl| {
                let vt = view_tbl.clone();
                let strip = action_strip(
                    "tbl-grid-ops",
                    [false, false, false, false],
                    [
                        "Add table row",
                        "Remove table row",
                        "Add table column",
                        "Remove table column",
                    ],
                    [
                        div().text_size(px(12.)).child("+ Row").into_any_element(),
                        div().text_size(px(12.)).child("− Row").into_any_element(),
                        div().text_size(px(12.)).child("+ Col").into_any_element(),
                        div().text_size(px(12.)).child("− Col").into_any_element(),
                    ],
                    window,
                    cx,
                    move |idx, _, cx| {
                        vt.update(cx, |this, cx| match idx {
                            0 => this.mutate_active_table(cx, |t| t.add_row()),
                            1 => this.mutate_active_table(cx, |t| t.remove_row()),
                            2 => this.mutate_active_table(cx, |t| t.add_col()),
                            _ => this.mutate_active_table(cx, |t| t.remove_col()),
                        });
                    },
                );
                col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(Grid::INSPECTOR_ROW_GAP))
                        .child(section_label(&format!("Table · {} × {}", tbl.rows, tbl.cols), fg))
                        .child(strip)
                        .child(
                            div()
                                .h(px(Grid::CONTROL_H))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_size(px(13.)).text_color(muted_fg).child("Header row"))
                                .child(
                                    Switch::new("tbl-header-switch")
                                        .checked(tbl.header_row)
                                        .on_change(move |on, _, _, cx| {
                                            view_hdr.update(cx, |s, cx| {
                                                s.mutate_active_table(cx, |t| t.header_row = on);
                                            });
                                        }),
                                ),
                        )
                        .animate("lay-table")
                        .add_effects(staggered_row_effects(1)),
                )
            },
        )
        // Contextual Code Block Controls
        .when_some(
            match &cur_kind {
                Some(BlockKind::Code(c)) => Some(c.clone()),
                _ => None,
            },
            |col, code| {
                col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(Grid::INSPECTOR_ROW_GAP))
                        .child(section_label("Code block", fg))
                        .child(
                            div()
                                .h(px(Grid::CONTROL_H))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(muted_fg)
                                        .child("Line numbers"),
                                )
                                .child(
                                    Switch::new("code-line-numbers-switch")
                                        .checked(code.show_line_numbers)
                                        .on_change(move |on, _, _, cx| {
                                            view_ln.update(cx, |s, cx| {
                                                s.mutate_active_code(cx, |c| {
                                                    c.show_line_numbers = on;
                                                });
                                            });
                                        }),
                                ),
                        )
                        .animate("lay-code")
                        .add_effects(staggered_row_effects(1)),
                )
            },
        )
        // Contextual Placed Figure Controls with dot+word status (no pills!)
        .when_some(
            match &cur_kind {
                Some(BlockKind::Image(img)) => Some(img.clone()),
                _ => None,
            },
            |col, img| {
                let budget = everyword_core::SpaceBudget {
                    available_width_pt: page_setup.content_width_pt(),
                    remaining_height_pt: page_setup.content_height_pt(),
                };
                let fit = check_image_fit(
                    img.intrinsic,
                    img.display_width_pt,
                    img.display_height_pt,
                    budget,
                );
                let (dot_hex, fit_text) = match fit {
                    FitOutcome::Fits { .. } => (
                        ChromeColors::MINT,
                        format!(
                            "Fits page · {:.0} × {:.0} pt",
                            img.display_width_pt, img.display_height_pt
                        ),
                    ),
                    FitOutcome::NotEnoughSpace { .. } => {
                        (ChromeColors::AMBER, "Exceeds page bounds".to_string())
                    }
                };
                let vi = view_img.clone();
                let scale_strip = action_strip(
                    "img-scale-strip",
                    [false, false],
                    ["Scale figure down", "Scale figure up"],
                    [
                        div().text_size(px(12.)).child("Smaller").into_any_element(),
                        div().text_size(px(12.)).child("Larger").into_any_element(),
                    ],
                    window,
                    cx,
                    move |idx, _, cx| {
                        vi.update(cx, |this, cx| {
                            this.scale_active_image(if idx == 0 { 0.9 } else { 1.1 }, cx);
                        });
                    },
                );
                col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(Grid::INSPECTOR_ROW_GAP))
                        .child(section_label("Figure", fg))
                        .child(status_dot_row(dot_hex, fit_text))
                        .child(scale_strip)
                        .animate("lay-figure")
                        .add_effects(staggered_row_effects(1)),
                )
            },
        )
        .into_any_element()
}

fn render_more_tab(
    view: parallax::gpui::Entity<EditorShell>,
    active_style: &StyleDef,
    _border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut App,
) -> AnyElement {
    let (next_style_select, status_note, saved_style_sets) = {
        let shell = view.read(cx);
        (
            shell.next_style_select.clone(),
            shell.status_note.clone(),
            shell.saved_style_sets.clone(),
        )
    };
    let style_id = active_style.id.clone();
    let has_accent = active_style.decoration.left_accent_rgb.is_some();
    let has_callout = active_style.decoration.background_rgb.is_some();
    let has_border = active_style.decoration.border_rgb.is_some();
    let has_auto_num = active_style.numbering.is_some();

    let view_accent = view.clone();
    let view_bg = view.clone();
    let view_border = view.clone();
    let view_num = view.clone();
    let view_save_vault = view.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_SECTION_GAP))
        // 1. Flow & Numbering
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Flow", fg))
                .child(grid_control_row(
                    "Next paragraph",
                    muted_fg,
                    Select::new("inspector-next-style", &next_style_select)
                        .w_full()
                        .size(ControlSize::Medium)
                        .label("Following Paragraph Style")
                        .accessibility_id("inspector-next-style")
                        .into_any_element(),
                ))
                .child(grid_control_row(
                    "Keep with next",
                    muted_fg,
                    Switch::new("more-keep-with-next")
                        .checked(active_style.keep_with_next)
                        .accessibility_label("Keep with next paragraph on the same page")
                        .on_change({
                            let (view, id) = (view.clone(), style_id.clone());
                            move |on, _, window, cx| {
                                view.update(cx, |s, cx| {
                                    s.mutate_style(&id, window, cx, |def| def.keep_with_next = on);
                                });
                            }
                        })
                        .into_any_element(),
                ))
                .child(
                    div()
                        .h(px(Grid::CONTROL_H))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(muted_fg)
                                .child("Auto-numbering"),
                        )
                        .child(Switch::new("more-auto-num-switch").checked(has_auto_num).on_change({
                            let id = style_id.clone();
                            move |on, _, window, cx| {
                                view_num.update(cx, |s, cx| {
                                    s.mutate_style(&id, window, cx, |def| {
                                        def.numbering = on.then(|| AutoNumbering {
                                            counter: def.id.as_str().to_string(),
                                            prefix: "Q".to_string(),
                                            suffix: ". ".to_string(),
                                            format: NumberingFormat::Decimal,
                                            reset_on: Some(StyleId::new("heading-1")),
                                        });
                                        def.list_kind = if on {
                                            everyword_core::ListKind::CustomStyle
                                        } else {
                                            everyword_core::ListKind::None
                                        };
                                    });
                                });
                            }
                        })),
                )
                .animate("more-flow")
                .add_effects(staggered_row_effects(0)),
        )
        // 2. Block Decoration
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Rules & Fill", fg))
                .child(toggle_row(
                    "Left accent bar",
                    "more-left-accent",
                    has_accent,
                    style_id.clone(),
                    view_accent,
                    |def, on| {
                        def.decoration.left_accent_rgb = on.then_some(ChromeColors::PURPLE);
                        def.decoration.left_accent_pt = if on { 2.5 } else { 0.0 };
                        sync_padding(def);
                    },
                ))
                .child(toggle_row(
                    "Tinted surface",
                    "more-callout-bg",
                    has_callout,
                    style_id.clone(),
                    view_bg,
                    |def, on| {
                        def.decoration.background_rgb = on.then_some(0xf4f2ff);
                        sync_padding(def);
                    },
                ))
                .child(toggle_row(
                    "Outline",
                    "more-border",
                    has_border,
                    style_id,
                    view_border,
                    |def, on| {
                        def.decoration.border_rgb = on.then_some(0xdadadd);
                        def.decoration.border_pt = if on { 1.0 } else { 0.0 };
                        sync_padding(def);
                    },
                ))
                .animate("more-deco")
                .add_effects(staggered_row_effects(1)),
        )
        // 3. Vault Style Sets (staggered rows)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Style sets", fg))
                .child(
                    Button::new("vault-save-styles")
                        .w_full()
                        .size(ControlSize::Medium)
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Save current style set to local vault")
                        .child("Save style set")
                        .on_click(move |_: &ClickEvent, _, cx| {
                            view_save_vault.update(cx, |this, cx| {
                                this.save_style_set_to_vault(cx);
                            });
                        }),
                )
                .when_some(status_note.as_ref(), |col, note| {
                    col.child(status_dot_row(ChromeColors::MINT, note.clone()))
                })
                .children(
                    saved_style_sets
                        .into_iter()
                        .enumerate()
                        .map(|(i, slug)| {
                            let label = slug.clone();
                            let v_load = view.clone();
                            Button::new(SharedString::from(format!("vault-load-{slug}")))
                                .w_full()
                                .size(ControlSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .accessibility_label(format!("Apply style set {label}"))
                                .child(label)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    v_load.update(cx, |this, cx| {
                                        this.load_style_set_from_vault(&slug, window, cx);
                                    });
                                })
                                .animate(SharedString::from(format!("vault-row-{i}")))
                                .add_effects(staggered_row_effects(i + 2))
                        }),
                )
                .animate("more-vault")
                .add_effects(staggered_row_effects(2)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_document_inspector(
    view: parallax::gpui::Entity<EditorShell>,
    _inner_width_px: f32,
    _border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (
        is_letter,
        words,
        chars,
        pages,
        margin_top_spin,
        margin_bottom_spin,
        margin_side_spin,
    ) = {
        let shell = view.read(cx);
        let is_letter =
            (shell.document.page_setup.width_pt - PageSetup::US_LETTER.width_pt).abs() < 1.0;
        let (words, chars) = shell.document_counts;
        let pages = shell.doc_layout.page_count();
        (
            is_letter,
            words,
            chars,
            pages,
            shell.margin_top_spin.clone(),
            shell.margin_bottom_spin.clone(),
            shell.margin_side_spin.clone(),
        )
    };
    let vp1 = view.clone();
    let vp2 = view.clone();

    // CreatorStudio square tiles (`US Letter` vs `A4`) instead of connected pill outlines!
    let paper_tiles = div()
        .w_full()
        .flex()
        .flex_row()
        .gap(px(8.))
        .child(square_tile(
            SharedString::from("paper-tile-letter"),
            "US Letter",
            Some("8.5 × 11 in"),
            is_letter,
            window,
            cx,
            move |_, window, cx| {
                vp1.update(cx, |s, cx| {
                    s.edit(EditGroup::Discrete, cx, |d| d.page_setup = PageSetup::US_LETTER);
                    // The new paper carries its own margins; keep the margin fields in step.
                    s.sync_inspector_widgets(window, cx);
                });
            },
        ))
        .child(square_tile(
            SharedString::from("paper-tile-a4"),
            "A4",
            Some("210 × 297 mm"),
            !is_letter,
            window,
            cx,
            move |_, window, cx| {
                vp2.update(cx, |s, cx| {
                    s.edit(EditGroup::Discrete, cx, |d| d.page_setup = PageSetup::A4);
                    // The new paper carries its own margins; keep the margin fields in step.
                    s.sync_inspector_widgets(window, cx);
                });
            },
        ));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_SECTION_GAP))
        // 1. Paper Format
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Paper", fg))
                .child(paper_tiles)
                .animate("doc-paper")
                .add_effects(staggered_row_effects(0)),
        )
        // 2. Margins (aligned to 96px control column)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Margins", fg))
                .child(spin_labeled_row(
                    "Top",
                    "spin-margin-top",
                    &margin_top_spin,
                    muted_fg,
                ))
                .child(spin_labeled_row(
                    "Bottom",
                    "spin-margin-bottom",
                    &margin_bottom_spin,
                    muted_fg,
                ))
                .child(spin_labeled_row(
                    "Sides",
                    "spin-margin-side",
                    &margin_side_spin,
                    muted_fg,
                ))
                .animate("doc-margins")
                .add_effects(staggered_row_effects(1)),
        )
        // Header & footer fields: click a page's header or footer to edit it; these tokens fill in.
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(section_label("Headers & footers", fg))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(muted_fg)
                        .child("Click a header or footer on the page to edit it. Fields:"),
                )
                .children(BAND_FIELDS.iter().map(|(token, meaning)| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .child(div().w(px(56.)).text_color(fg).child(*token))
                        .child(div().text_color(muted_fg).child(*meaning))
                })),
        )
        // 3. Templates (staggered 12ms apart)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Templates", fg))
                .children(
                    TemplateKind::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(idx, (kind, label))| {
                            let vt = view.clone();
                            Button::new(SharedString::from(format!("doc-tpl-{label}")))
                                .w_full()
                                .size(ControlSize::Medium)
                                .variant(ButtonVariant::Secondary)
                                .accessibility_label(format!("Load {label} template"))
                                .child(label)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    vt.update(cx, |this, cx| {
                                        this.load_template(kind, window, cx);
                                    });
                                })
                                .animate(SharedString::from(format!("doc-tpl-anim-{idx}")))
                                .add_effects(staggered_row_effects(idx + 2))
                        }),
                )
                .animate("doc-templates")
                .add_effects(staggered_row_effects(2)),
        )
        // 4. Clean tabular statistics row
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(section_label("Document", fg))
                .child(stat_row("Pages", pages.to_string(), muted_fg, fg))
                .child(stat_row("Words", words.to_string(), muted_fg, fg))
                .child(stat_row("Characters", chars.to_string(), muted_fg, fg))
                .animate("doc-stats")
                .add_effects(staggered_row_effects(3)),
        )
        .into_any_element()
}

/// Renders the Predictable Figure Staging & Fit-Validation glass sheet.
/// Hosted inside a `Presence` wrapper in `lib.rs` so it scales from `0.95` out of the trigger
/// and exits in `160ms` (`-20%`) back toward the trigger.
#[allow(clippy::too_many_arguments)]
pub fn render_image_staging_panel(
    staging: &ImageStagingState,
    view: parallax::gpui::Entity<EditorShell>,
    muted_fg: Hsla,
    fg: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let ImageStagingState::Staging {
        visual,
        ref caption,
        width_pt,
        height_pt,
        lock_aspect,
        align,
        budget,
        ref fit,
        ..
    } = *staging
    else {
        return div().into_any_element();
    };
    let (stage_width_spin, stage_height_spin) = {
        let shell = view.read(cx);
        (shell.stage_width_spin.clone(), shell.stage_height_spin.clone())
    };

    let fits = matches!(fit, FitOutcome::Fits { .. });
    let view_close = view.clone();
    let view_lock = view.clone();
    let view_align = view.clone();
    let view_shrink = view.clone();
    let view_cancel = view.clone();
    let view_commit = view.clone();

    let align_idx = match align {
        TextAlign::Left | TextAlign::Justify => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
    };

    // CreatorStudio square tiles (zero wrapped pills!)
    let kind_labels: [(ImageVisualKind, &'static str); 3] = [
        (ImageVisualKind::CircuitSchematic, "Schematic"),
        (ImageVisualKind::ArchitectureDiagram, "Diagram"),
        (ImageVisualKind::WaveformPlot, "Waveform"),
    ];
    let mut kind_row = div().w_full().flex().flex_row().gap(px(8.));
    for (kind, short_label) in kind_labels {
        let v_kind = view.clone();
        let cap = caption.clone();
        kind_row = kind_row.child(square_tile(
            SharedString::from(format!("stage-kind-{short_label}")),
            short_label,
            None,
            kind == visual,
            window,
            cx,
            move |_, window, cx| {
                v_kind.update(cx, |this, cx| {
                    this.dispatch_image_staging(
                        ImageStagingEvent::Open {
                            visual: kind,
                            caption: cap.clone(),
                            budget,
                        },
                        window,
                        cx,
                    );
                });
            },
        ));
    }

    let align_rail = sliding_rail(
        "stage-align-rail",
        Some(align_idx),
        144.0,
        ["Align Left", "Align Center", "Align Right"],
        [
            vector_icon(IconGlyph::AlignLeft, 14., fg).into_any_element(),
            vector_icon(IconGlyph::AlignCenter, 14., fg).into_any_element(),
            vector_icon(IconGlyph::AlignRight, 14., fg).into_any_element(),
        ],
        window,
        cx,
        move |idx, window, cx| {
            let a = match idx {
                1 => TextAlign::Center,
                2 => TextAlign::Right,
                _ => TextAlign::Left,
            };
            view_align.update(cx, |s, cx| {
                s.dispatch_image_staging(ImageStagingEvent::SetAlign(a), window, cx);
            });
        },
    );

    let rim: Hsla = if fits {
        Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.08,
        }
    } else {
        rgb(ChromeColors::AMBER).opacity(0.65).into()
    };

    let card = apply_frost_glass(
        continuous(div(), Grid::INSPECTOR_RADIUS),
        cx,
        36.0,
        1.0,
    )
    .id("image-staging-overlay")
    .w(px(336.))
    .p(px(16.))
    .border_1()
    .border_color(rim)
    .shadow(floating_panel_shadows())
    .flex()
    .flex_col()
    .gap(px(12.))
    .child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(GpuiFontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child("Place figure"),
            )
            .child(
                Button::new("img-stage-close")
                    .w(px(28.))
                    .h(px(28.))
                    .variant(ButtonVariant::Ghost)
                    .accessibility_label("Cancel image placement")
                    .child(vector_icon(IconGlyph::Close, 14., muted_fg))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        view_close.update(cx, |this, cx| {
                            this.dispatch_image_staging(ImageStagingEvent::Cancel, window, cx);
                        });
                    }),
            ),
    )
    .child(kind_row)
    .child(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div().flex_1().child(spin_compact_col(
                    "Width",
                    "stage-w-spin",
                    &stage_width_spin,
                    muted_fg,
                )),
            )
            .child(
                div().flex_1().child(spin_compact_col(
                    "Height",
                    "stage-h-spin",
                    &stage_height_spin,
                    muted_fg,
                )),
            ),
    )
    .child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                Checkbox::new("stage-lock-aspect")
                    .state(if lock_aspect {
                        CheckboxState::Checked
                    } else {
                        CheckboxState::Unchecked
                    })
                    .accessibility_label("Constrain proportions")
                    .on_change(move |next, _, window, cx| {
                        view_lock.update(cx, |s, cx| {
                            s.dispatch_image_staging(
                                ImageStagingEvent::SetLockAspect(next == CheckboxState::Checked),
                                window,
                                cx,
                            );
                        });
                    })
                    .child(div().text_size(px(12.)).text_color(muted_fg).child("Lock ratio")),
            )
            .child(align_rail),
    )
    .child(match fit {
        FitOutcome::Fits { .. } => status_dot_row(
            ChromeColors::MINT,
            format!(
                "Fits remaining space · {width_pt:.0} × {height_pt:.0} pt (limit {:.0} × {:.0})",
                budget.available_width_pt, budget.remaining_height_pt
            ),
        )
        .into_any_element(),
        FitOutcome::NotEnoughSpace {
            overflow_width_pt,
            overflow_height_pt,
            suggested_width_pt,
            suggested_height_pt,
        } => div()
            .p(px(12.))
            .rounded(px(Grid::CONTROL_RADIUS))
            .bg(rgb(0x2e2614))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(status_dot_row(
                ChromeColors::AMBER,
                format!(
                    "Overflow +{overflow_width_pt:.0} × +{overflow_height_pt:.0} pt · suggested {suggested_width_pt:.0} × {suggested_height_pt:.0} pt"
                ),
            ))
            .child(
                Button::new("stage-shrink-to-fit")
                    .w_full()
                    .size(ControlSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .accessibility_label("Shrink image to fit available page space")
                    .child("Fit to remaining space")
                    .on_click(move |_: &ClickEvent, window, cx| {
                        view_shrink.update(cx, |this, cx| {
                            this.dispatch_image_staging(ImageStagingEvent::ShrinkToFit, window, cx);
                        });
                    }),
            )
            .into_any_element(),
    })
    .child(
        div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(
                Button::new("stage-cancel-btn")
                    .size(ControlSize::Medium)
                    .variant(ButtonVariant::Ghost)
                    .accessibility_label("Cancel")
                    .child("Cancel")
                    .on_click(move |_: &ClickEvent, window, cx| {
                        view_cancel.update(cx, |this, cx| {
                            this.dispatch_image_staging(ImageStagingEvent::Cancel, window, cx);
                        });
                    }),
            )
            .child(
                Button::new("stage-commit-btn")
                    .size(ControlSize::Medium)
                    .variant(ButtonVariant::Primary)
                    .disabled(!fits)
                    .accessibility_label("Place sized figure on page")
                    .child("Place")
                    .on_click(move |_: &ClickEvent, window, cx| {
                        view_commit.update(cx, |this, cx| {
                            this.commit_staged_image_with_flight(window, cx);
                        });
                    }),
            ),
    );

    card.into_any_element()
}

/// `CreatorStudio` dot + label status row (`7px` dot + `12px` medium label — never a pill).
pub(crate) fn status_dot_row(dot_hex: u32, text: impl Into<SharedString>) -> parallax::gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .w(px(7.))
                .h(px(7.))
                .rounded_full()
                .flex_shrink_0()
                .bg(rgb(dot_hex)),
        )
        .child(
            div()
                .text_size(px(12.))
                .font_weight(GpuiFontWeight::MEDIUM)
                .text_color(rgb(dot_hex))
                .child(text.into()),
        )
}

fn section_label(title: &str, fg: Hsla) -> parallax::gpui::Div {
    div()
        .text_size(px(13.))
        .font_weight(GpuiFontWeight::SEMIBOLD)
        .text_color(fg)
        .child(title.to_string())
}

/// Standard Golden-Ratio 2-column Inspector row: `flex_1` label + `12px` gap + `96px × 32px` control.
fn grid_control_row(label: &str, muted_fg: Hsla, right_control: AnyElement) -> parallax::gpui::Div {
    div()
        .w_full()
        .h(px(Grid::CONTROL_H))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(13.))
                .text_color(muted_fg)
                .child(label.to_string()),
        )
        .child(
            div()
                .w(px(Grid::INSPECTOR_CTRL_W))
                .flex_shrink_0()
                .child(right_control),
        )
}

fn spin_labeled_row(
    label: &str,
    id: &'static str,
    state: &parallax::gpui::Entity<parallax::widgets::SpinButtonState>,
    muted_fg: Hsla,
) -> parallax::gpui::Div {
    grid_control_row(
        label,
        muted_fg,
        SpinButton::new(id, state)
            .w_full()
            .accessibility_label(label.to_string())
            .into_any_element(),
    )
}

fn spin_compact_col(
    label: &str,
    id: &'static str,
    state: &parallax::gpui::Entity<parallax::widgets::SpinButtonState>,
    muted_fg: Hsla,
) -> parallax::gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().text_size(px(12.)).text_color(muted_fg).child(label.to_string()))
        .child(
            SpinButton::new(id, state)
                .w_full()
                .accessibility_label(label.to_string()),
        )
}

fn stat_row(label: &str, value: String, muted_fg: Hsla, fg: Hsla) -> parallax::gpui::Div {
    div()
        .w_full()
        .h(px(24.))
        .flex()
        .items_center()
        .justify_between()
        .child(div().text_size(px(13.)).text_color(muted_fg).child(label.to_string()))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(GpuiFontWeight::MEDIUM)
                .text_color(fg)
                .child(value),
        )
}

fn toggle_row(
    label: &'static str,
    switch_id: &'static str,
    checked: bool,
    style_id: StyleId,
    view: parallax::gpui::Entity<EditorShell>,
    apply: fn(&mut StyleDef, bool),
) -> parallax::gpui::Div {
    div()
        .w_full()
        .h(px(Grid::CONTROL_H))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(ChromeColors::MUTED_FG))
                .child(label),
        )
        .child(Switch::new(switch_id).checked(checked).on_change(
            move |on, _, window, cx| {
                view.update(cx, |this, cx| {
                    this.mutate_style(&style_id, window, cx, |def| apply(def, on));
                });
            },
        ))
}

fn sync_padding(def: &mut StyleDef) {
    let decorated = def.decoration.left_accent_rgb.is_some()
        || def.decoration.background_rgb.is_some()
        || def.decoration.border_rgb.is_some();
    def.decoration.padding_pt = if decorated { 8.0 } else { 0.0 };
}
