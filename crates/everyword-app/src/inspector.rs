//! Apple Pages Format & Document Inspector (`Style | Layout | More` + `Document` setup).
//!
//! Built with Parallax's generic widget suite (`Select`, `SpinButton` with stacked `⌃⌄` steppers,
//! connected `ButtonGroup`s, `SegmentedControl`, `Popover`, `ColorPicker`, `Expander`, `Checkbox`,
//! and `Switch`) styled in Dark Chrome + Purple Accents to match the Pages reference editor.

use everyword_core::{
    AutoNumbering, BlockKind, FitOutcome, ImageStagingEvent, ImageStagingState, ImageVisualKind,
    NumberingFormat, PageSetup, StyleDef, StyleId, TemplateKind, TextAlign, check_image_fit,
};
use parallax::gpui::{
    Anchor, AnyElement, ClickEvent, Context, FontWeight as GpuiFontWeight, Hsla, SharedString, div,
    prelude::*, px, rgb,
};
use parallax::widgets::{
    Button, ButtonGroup, ButtonGroupKind, ButtonGroupSelection, ButtonVariant, Checkbox,
    CheckboxState, ColorPicker, ControlSize, Disclosure, Expander, ExpanderPart, Popover,
    SegmentItem, SegmentedControl, Select, SpinButton, Switch,
};

use crate::editor::map_weight;
use crate::icons::{IconGlyph, vector_icon};
use crate::theme::ChromeColors;
use crate::{EditorShell, FormatTab, InspectorMode};

/// Curated palette swatches shown inside the `Text Color` `ColorPicker` popover.
const TEXT_COLOR_SWATCHES: [u32; 8] = [
    0x111827, // Deep ink
    0x374151, // Charcoal
    0x7c3aed, // Purple accent
    0x2563eb, // Royal blue
    0x0f766e, // Teal
    0xb45309, // Warm amber
    0xbe123c, // Crimson
    0x15803d, // Forest green
];

const PREFIX_PRESETS: [(&str, &str); 4] = [
    ("Q", ". "),
    ("Step ", ": "),
    ("AI-", " · "),
    ("Sec ", ": "),
];

/// Crisp Apple Pages joined segmented/action bar (`rounded(6px)` outer corners, `1px` inner
/// hairline dividers, equal `flex-1` segments, vivid purple active fill).
pub(crate) fn pages_bar<const N: usize>(
    id_prefix: &'static str,
    active: [bool; N],
    labels: [&'static str; N],
    contents: [AnyElement; N],
    on_pick: impl Fn(usize, &mut parallax::gpui::Window, &mut parallax::gpui::App) + Clone + 'static,
) -> parallax::gpui::Div {
    let border: Hsla = rgb(ChromeColors::BORDER).into();
    let control: Hsla = rgb(ChromeColors::CONTROL_BG).into();
    let hover_bg: Hsla = rgb(ChromeColors::CONTROL_HOVER).into();
    let purple: Hsla = rgb(ChromeColors::PURPLE_ACTIVE).into();

    let mut row = div()
        .w_full()
        .h(px(28.))
        .rounded(px(6.))
        .overflow_hidden()
        .bg(control)
        .border_1()
        .border_color(border)
        .flex()
        .flex_row()
        .items_center();

    for (idx, ((is_on, a11y), child)) in active
        .into_iter()
        .zip(labels)
        .zip(contents)
        .enumerate()
    {
        if idx > 0 {
            row = row.child(div().w(px(1.)).h_full().bg(border));
        }
        let cb = on_pick.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!("{id_prefix}-{idx}")))
                .role(parallax::gpui::Role::Button)
                .aria_label(a11y)
                .flex_1()
                .h_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .when(is_on, |d| d.bg(purple).text_color(rgb(0xffffff)))
                .when(!is_on, |d| d.hover(move |s| s.bg(hover_bg)))
                .on_click(move |_: &ClickEvent, window, cx| cb(idx, window, cx))
                .child(child),
        );
    }
    row
}

const FORMAT_CYCLE: [(NumberingFormat, &str); 4] = [
    (NumberingFormat::Decimal, "1, 2, 3"),
    (NumberingFormat::UpperAlpha, "A, B, C"),
    (NumberingFormat::LowerAlpha, "a, b, c"),
    (NumberingFormat::UpperRoman, "I, II, III"),
];

pub fn render_inspector_sidebar(
    shell: &EditorShell,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    match shell.inspector_mode {
        InspectorMode::Format => render_format_inspector(shell, border, muted_fg, fg, cx),
        InspectorMode::Document => render_document_inspector(shell, border, muted_fg, fg, cx),
    }
}

fn render_format_inspector(
    shell: &EditorShell,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let context_title = match shell.document.blocks.get(shell.sel_head.block_idx).map(|b| &b.kind) {
        Some(BlockKind::Table(_)) => "Text · Table",
        Some(BlockKind::Image(_)) => "Image",
        Some(BlockKind::Code(_)) => "Text · Code",
        _ => "Text",
    };

    let active_style = shell
        .document
        .styles
        .get(&shell.selected_style)
        .cloned()
        .unwrap_or_else(|| {
            everyword_core::StyleSet::default_presets()
                .get(&StyleId::new("body"))
                .cloned()
                .unwrap_or_else(|| shell.fallback_body_style())
        });

    let preview_family = shell.fonts.family_for(&active_style.font_family);
    let preview_weight = map_weight(active_style.font_weight);
    let preview_size = px(active_style.font_size_pt.clamp(12.0, 20.0));
    let preview_italic = active_style.italic;
    let preview_name = active_style.name.clone();
    let preview_color: Hsla = rgb(active_style.text_rgb).into();

    let all_styles: Vec<StyleDef> = shell
        .document
        .styles
        .ordered_styles()
        .into_iter()
        .cloned()
        .collect();
    let selected_id = shell.selected_style.clone();
    let can_delete = !active_style.built_in;
    let fonts = shell.fonts.clone();
    let view_drawer = cx.entity().clone();
    let view_tabs = cx.entity().clone();

    // Large white Paragraph Style preview button (opens the Paragraph Styles popover drawer)
    let style_card_trigger = Button::new("paragraph-style-drawer-btn")
        .w_full()
        .h(px(46.))
        .variant(ButtonVariant::Secondary)
        .accessibility_label("Choose paragraph style")
        .child(
            div()
                .w_full()
                .h(px(42.))
                .px(px(12.))
                .rounded(px(7.))
                .bg(rgb(0xffffff))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(preview_family)
                        .font_weight(preview_weight)
                        .when(preview_italic, |d| d.italic())
                        .text_size(preview_size)
                        .text_color(preview_color)
                        .child(preview_name),
                )
                .child(vector_icon(
                    IconGlyph::ChevronDown,
                    14.,
                    rgb(0x6b7280).into(),
                )),
        );

    let style_drawer = Popover::new("paragraph-style-popover")
        .w_full()
        .anchor(Anchor::TopLeft)
        .accessibility_label("Paragraph Styles")
        .trigger(style_card_trigger)
        .content(move |popover_state, _window, cx_pop| {
            let pop_entity = cx_pop.entity().clone();
            let view_create = view_drawer.clone();
            let view_del = view_drawer.clone();
            let pop_create = pop_entity.clone();
            let pop_del = pop_entity.clone();

            div()
                .w(px(248.))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .pb(px(6.))
                        .border_b_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(GpuiFontWeight::SEMIBOLD)
                                .text_color(muted_fg)
                                .child("Paragraph Styles"),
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
                                        .child("+ Style")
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
                .children(all_styles.into_iter().map(|st| {
                    let id = st.id.clone();
                    let is_cur = id == selected_id;
                    let fam = fonts.family_for(&st.font_family);
                    let wt = map_weight(st.font_weight);
                    let sz = px(st.font_size_pt.clamp(11.0, 17.5));
                    let view_pick = view_drawer.clone();
                    let pop_pick = pop_entity.clone();
                    let _ = popover_state;

                    div()
                        .id(SharedString::from(format!("drawer-style-{}", id.as_str())))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .when(is_cur, |d| {
                            d.bg(rgb(ChromeColors::PURPLE_ACTIVE).opacity(0.24))
                                .border_1()
                                .border_color(rgb(ChromeColors::PURPLE))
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
                                .text_size(sz)
                                .text_color(fg)
                                .child(st.name),
                        )
                        .when(is_cur, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(ChromeColors::PURPLE_SOFT))
                                    .child("✓"),
                            )
                        })
                }))
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.))
        // Centered subtle top label ("Text" / "Image" / "Text · Table")
        .child(
            div()
                .w_full()
                .pb(px(4.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .font_weight(GpuiFontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .child(context_title),
                ),
        )
        // Large white Paragraph Style card
        .child(style_drawer)
        // 3-way SegmentedControl: `Style | Layout | More`
        .child(
            SegmentedControl::new("format-inspector-tabs")
                .w_full()
                .segments(
                    FormatTab::ALL
                        .iter()
                        .map(|(_, label)| SegmentItem::new(*label)),
                )
                .selected(Some(shell.format_tab.index()))
                .accessibility_label("Format inspector tabs")
                .on_change(move |index, _, cx| {
                    view_tabs.update(cx, |this, cx| {
                        this.format_tab = FormatTab::from_index(index);
                        cx.notify();
                    });
                }),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        .child(match shell.format_tab {
            FormatTab::Style => render_style_tab(shell, &active_style, border, muted_fg, fg, cx),
            FormatTab::Layout => render_layout_tab(shell, &active_style, border, muted_fg, fg, cx),
            FormatTab::More => render_more_tab(shell, &active_style, border, muted_fg, fg, cx),
        })
        .into_any_element()
}

fn render_style_tab(
    shell: &EditorShell,
    active_style: &StyleDef,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let active_fmt = shell.effective_typing_format();
    let bold_on = active_fmt.has(everyword_core::FormatFlag::Bold);
    let italic_on = active_fmt.has(everyword_core::FormatFlag::Italic);
    let underline_on = active_fmt.has(everyword_core::FormatFlag::Underline);
    let strike_on = active_fmt.has(everyword_core::FormatFlag::Strikethrough);
    let code_on = active_fmt.has(everyword_core::FormatFlag::InlineCode);

    let cur_color_hex = active_fmt.text_rgb.unwrap_or(active_style.text_rgb);
    let cur_align = shell.document.effective_align(shell.sel_head.block_idx);
    let align_index = match cur_align {
        TextAlign::Left => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
        TextAlign::Justify => 3,
    };

    let view_bius = cx.entity().clone();
    let view_gear = cx.entity().clone();
    let view_align = cx.entity().clone();
    let view_indent = cx.entity().clone();
    let view_spacing_disc = cx.entity().clone();
    let view_dropcap = cx.entity().clone();
    let color_picker_state = shell.color_picker_state.clone();
    let style_id = active_style.id.clone();

    // Gear `⚙⌄` advanced character options popover
    let gear_popover = Popover::new("char-gear-popover")
        .anchor(Anchor::TopRight)
        .accessibility_label("Advanced character options")
        .trigger(
            Button::new("char-gear-btn")
                .size(ControlSize::Medium)
                .variant(if code_on {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .accessibility_label("Advanced character options")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(vector_icon(IconGlyph::Gear, 14., fg))
                        .child(vector_icon(IconGlyph::ChevronDown, 11., muted_fg)),
                ),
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
                .w(px(210.))
                .p(px(6.))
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
                        .child("Inline Code  </>")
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
                        .child("Clear Character Overrides")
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
                        .child("Update Style from Selection")
                        .on_click(move |_: &ClickEvent, window, cx| {
                            v3.update(cx, |s, cx| s.redefine_style_from_cursor(window, cx));
                            p3.update(cx, |p, cx| p.dismiss(window, cx));
                        }),
                )
        });

    // `Text Color` split swatch + spectrum wheel popover
    let color_popover = Popover::new("text-color-popover")
        .anchor(Anchor::TopRight)
        .accessibility_label("Choose text color")
        .trigger(
            Button::new("text-color-well-btn")
                .size(ControlSize::Small)
                .variant(ButtonVariant::Secondary)
                .accessibility_label("Text color")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .w(px(30.))
                                .h(px(16.))
                                .rounded(px(3.))
                                .bg(rgb(cur_color_hex))
                                .border_1()
                                .border_color(rgb(0x6b7280)),
                        )
                        .child(
                            div()
                                .w(px(14.))
                                .h(px(14.))
                                .rounded(px(7.))
                                .bg(rgb(ChromeColors::PURPLE))
                                .border_1()
                                .border_color(rgb(0xffffff)),
                        ),
                ),
        )
        .content(move |_, _, _| {
            div()
                .w(px(244.))
                .p(px(8.))
                .child(
                    ColorPicker::new(&color_picker_state)
                        .accessibility_label("Text color")
                        .swatches(TEXT_COLOR_SWATCHES.into_iter().map(|h| rgb(h).into())),
                )
        });

    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        // ── FONT SECTION ──────────────────────────────────────────────────
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(section_label("Font", fg))
                // 1. Font Family Select
                .child(
                    Select::new("inspector-font-family", &shell.font_family_select)
                        .w_full()
                        .size(ControlSize::Medium)
                        .label("Font Family")
                        .accessibility_id("inspector-font-family"),
                )
                // 2. Weight/Face Select + Point Size SpinButton (`13 pt ⌃⌄`)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div().flex_1().min_w(px(0.)).child(
                                Select::new("inspector-font-face", &shell.font_face_select)
                                    .w_full()
                                    .size(ControlSize::Medium)
                                    .label("Font Face")
                                    .accessibility_id("inspector-font-face"),
                            ),
                        )
                        .child(
                            div()
                                .w(px(90.))
                                .flex_shrink_0()
                                .child(
                                    SpinButton::new("inspector-font-size", &shell.font_size_spin)
                                        .w_full()
                                        .accessibility_label("Font size in points"),
                                ),
                        ),
                )
                // 3. Joined full-width `[ B | I | U | S ]` + `[ ⚙⌄ ]` (Apple Pages style)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div().flex_1().child(pages_bar(
                                "inline-bius",
                                [bold_on, italic_on, underline_on, strike_on],
                                ["Bold", "Italic", "Underline", "Strikethrough"],
                                [
                                    div()
                                        .font_weight(GpuiFontWeight::BOLD)
                                        .text_xs()
                                        .child("B")
                                        .into_any_element(),
                                    div()
                                        .font_family(shell.fonts.serif.clone())
                                        .italic()
                                        .text_xs()
                                        .child("I")
                                        .into_any_element(),
                                    div().underline().text_xs().child("U").into_any_element(),
                                    div().line_through().text_xs().child("S").into_any_element(),
                                ],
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
                            )),
                        )
                        .child(gear_popover),
                )
                // 4. Character Styles dropdown row
                .child(
                    div()
                        .w_full()
                        .pt(px(2.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(div().text_xs().text_color(muted_fg).child("Character Styles"))
                        .child(
                            div().w(px(124.)).child(
                                Select::new("inspector-char-style", &shell.char_style_select)
                                    .w_full()
                                    .size(ControlSize::Small)
                                    .label("Character Style")
                                    .accessibility_id("inspector-char-style"),
                            ),
                        ),
                ),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // ── TEXT COLOR ROW ────────────────────────────────────────────────
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(fg).child("Text Color"))
                .child(color_popover),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // ── ALIGNMENT & INDENT ROWS (Full-width joined Apple Pages bars) ──
        .child(
            div()
                .id("paragraph-align-group")
                .w_full()
                .role(parallax::gpui::Role::Group)
                .aria_label("Paragraph alignment")
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(pages_bar(
                    "paragraph-align",
                    [
                        align_index == 0,
                        align_index == 1,
                        align_index == 2,
                        align_index == 3,
                    ],
                    ["Align Left", "Align Center", "Align Right", "Justify"],
                    [
                        vector_icon(IconGlyph::AlignLeft, 15., if align_index == 0 { rgb(0xffffff).into() } else { fg })
                            .into_any_element(),
                        vector_icon(IconGlyph::AlignCenter, 15., if align_index == 1 { rgb(0xffffff).into() } else { fg })
                            .into_any_element(),
                        vector_icon(IconGlyph::AlignRight, 15., if align_index == 2 { rgb(0xffffff).into() } else { fg })
                            .into_any_element(),
                        vector_icon(IconGlyph::AlignJustify, 15., if align_index == 3 { rgb(0xffffff).into() } else { fg })
                            .into_any_element(),
                    ],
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
                ))
                .child(pages_bar(
                    "paragraph-indent",
                    [false, false],
                    ["Decrease Indent", "Increase Indent"],
                    [
                        vector_icon(IconGlyph::Outdent, 15., fg).into_any_element(),
                        vector_icon(IconGlyph::Indent, 15., fg).into_any_element(),
                    ],
                    move |idx, window, cx| {
                        view_indent.update(cx, |s, cx| {
                            s.adjust_paragraph_indent(if idx == 0 { -1 } else { 1 }, window, cx);
                        });
                    },
                )),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // ── COLLAPSIBLE SPACING SECTION ───────────────────────────────────
        .child(
            Expander::new("inspector-spacing-expander")
                .title("Spacing")
                .state(shell.spacing_disclosure)
                .part(ExpanderPart::Header, |s| s.px(px(2.)).py(px(2.)))
                .on_change(move |next: Disclosure, _, cx| {
                    view_spacing_disc.update(cx, |s, cx| {
                        s.spacing_disclosure = next;
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .pt(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w(px(120.))
                                        .h(px(28.))
                                        .px(px(9.))
                                        .rounded(px(6.))
                                        .bg(rgb(ChromeColors::CONTROL_BG))
                                        .border_1()
                                        .border_color(border)
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_xs().text_color(fg).child("Lines"))
                                        .child(vector_icon(IconGlyph::ChevronDown, 12., muted_fg)),
                                )
                                .child(
                                    div().w(px(94.)).child(
                                        SpinButton::new("spin-line-height", &shell.line_height_spin)
                                            .w_full()
                                            .accessibility_label("Line spacing multiplier"),
                                    ),
                                ),
                        )
                        .child(spin_labeled_row(
                            "Before Paragraph",
                            "spin-space-before",
                            &shell.space_before_spin,
                            muted_fg,
                        ))
                        .child(spin_labeled_row(
                            "After Paragraph",
                            "spin-space-after",
                            &shell.space_after_spin,
                            muted_fg,
                        )),
                ),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // ── BULLETS & LISTS SECTION (Quick dropdown inline + expandable details) ──
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(fg).child("› Bullets & Lists"))
                        .child(
                            div().w(px(124.)).child(
                                Select::new("inspector-list-kind", &shell.list_kind_select)
                                    .w_full()
                                    .size(ControlSize::Small)
                                    .label("Bullets and Lists")
                                    .accessibility_id("inspector-list-kind"),
                            ),
                        ),
                )
                .when_some(active_style.numbering.clone(), |col, rule| {
                    let fmt_label = FORMAT_CYCLE
                        .iter()
                        .find(|(f, _)| *f == rule.format)
                        .map_or("1, 2, 3", |(_, l)| *l);
                    let id_p = style_id.clone();
                    let id_f = style_id.clone();
                    col.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("cycle-auto-prefix")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .accessibility_label("Cycle auto-number prefix")
                                    .child(rule.format_label(1))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.mutate_style(&id_p, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    let i = PREFIX_PRESETS
                                                        .iter()
                                                        .position(|(p, _)| *p == num.prefix)
                                                        .unwrap_or(0);
                                                    let (p, s) = PREFIX_PRESETS
                                                        [(i + 1) % PREFIX_PRESETS.len()];
                                                    num.prefix = p.to_string();
                                                    num.suffix = s.to_string();
                                                }
                                            });
                                        },
                                    )),
                            )
                            .child(
                                Button::new("cycle-auto-fmt")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Cycle numbering format")
                                    .child(fmt_label)
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.mutate_style(&id_f, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    let i = FORMAT_CYCLE
                                                        .iter()
                                                        .position(|(f, _)| *f == num.format)
                                                        .unwrap_or(0);
                                                    num.format = FORMAT_CYCLE
                                                        [(i + 1) % FORMAT_CYCLE.len()]
                                                    .0;
                                                }
                                            });
                                        },
                                    )),
                            ),
                    )
                }),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // ── DROP CAP ROW ──────────────────────────────────────────────────
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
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
                        })
                        .child(div().text_xs().text_color(fg).child("Drop Cap")),
                )
                .child(
                    div()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(ChromeColors::CONTROL_BG))
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .font_weight(GpuiFontWeight::BOLD)
                        .text_color(if active_style.drop_cap {
                            rgb(ChromeColors::PURPLE_SOFT).into()
                        } else {
                            muted_fg
                        })
                        .child("A≡"),
                ),
        )
        .into_any_element()
}

fn render_layout_tab(
    shell: &EditorShell,
    active_style: &StyleDef,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let cur_idx = shell.sel_head.block_idx;
    let cur_kind = shell.document.blocks.get(cur_idx).map(|b| b.kind.clone());
    let view_hdr = cx.entity().clone();
    let view_ln = cx.entity().clone();

    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("Indents & Padding", fg))
                .child(spin_labeled_row(
                    "Style Indent (pt)",
                    "spin-style-indent",
                    &shell.indent_pt_spin,
                    muted_fg,
                ))
                .child(spin_labeled_row(
                    "Block Inset (pt)",
                    "spin-block-padding",
                    &shell.padding_pt_spin,
                    muted_fg,
                )),
        )
        // Contextual Table Controls when cursor is inside a Table
        .when_some(
            match &cur_kind {
                Some(BlockKind::Table(tbl)) => Some(tbl.clone()),
                _ => None,
            },
            |col, tbl| {
                col.child(div().w_full().h(px(1.)).bg(border)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(section_label(
                            &format!("Table ({}×{})", tbl.rows, tbl.cols),
                            fg,
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("tbl-add-row")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Secondary)
                                        .accessibility_label("Add table row")
                                        .child("+ Row")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.mutate_active_table(cx, |t| t.add_row());
                                        })),
                                )
                                .child(
                                    Button::new("tbl-rem-row")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Ghost)
                                        .accessibility_label("Remove table row")
                                        .child("− Row")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.mutate_active_table(cx, |t| t.remove_row());
                                        })),
                                )
                                .child(
                                    Button::new("tbl-add-col")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Secondary)
                                        .accessibility_label("Add table column")
                                        .child("+ Col")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.mutate_active_table(cx, |t| t.add_col());
                                        })),
                                )
                                .child(
                                    Button::new("tbl-rem-col")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Ghost)
                                        .accessibility_label("Remove table column")
                                        .child("− Col")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.mutate_active_table(cx, |t| t.remove_col());
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().text_color(muted_fg).child("Header Row"))
                                .child(
                                    Switch::new("tbl-header-switch")
                                        .checked(tbl.header_row)
                                        .on_change(move |on, _, _, cx| {
                                            view_hdr.update(cx, |s, cx| {
                                                s.mutate_active_table(cx, |t| t.header_row = on);
                                            });
                                        }),
                                ),
                        ),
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
                col.child(div().w_full().h(px(1.)).bg(border)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(section_label("Code Block", fg))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().text_color(muted_fg).child("Line Numbers"))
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
                        ),
                )
            },
        )
        // Contextual Placed Image Controls with Live Fit Check
        .when_some(
            match &cur_kind {
                Some(BlockKind::Image(img)) => Some(img.clone()),
                _ => None,
            },
            |col, img| {
                let budget = everyword_core::SpaceBudget {
                    available_width_pt: shell.document.page_setup.content_width_pt(),
                    remaining_height_pt: shell.document.page_setup.content_height_pt(),
                };
                let fit = check_image_fit(
                    img.intrinsic,
                    img.display_width_pt,
                    img.display_height_pt,
                    budget,
                );
                let fit_text = match fit {
                    FitOutcome::Fits { .. } => {
                        format!("Fits page ({:.0}×{:.0} pt)", img.display_width_pt, img.display_height_pt)
                    }
                    FitOutcome::NotEnoughSpace { .. } => "Exceeds page bounds!".to_string(),
                };
                col.child(div().w_full().h(px(1.)).bg(border)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(section_label("Placed Figure", fg))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(ChromeColors::PURPLE_SOFT))
                                .child(fit_text),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("img-shrink-btn")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Secondary)
                                        .accessibility_label("Scale figure down by 10 percent")
                                        .child("− 10%")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.scale_active_image(0.9, cx);
                                        })),
                                )
                                .child(
                                    Button::new("img-grow-btn")
                                        .size(ControlSize::Small)
                                        .variant(ButtonVariant::Secondary)
                                        .accessibility_label("Scale figure up within fit budget")
                                        .child("+ 10% (Safe)")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.scale_active_image(1.1, cx);
                                        })),
                                ),
                        ),
                )
            },
        )
        .child(
            div()
                .pt(px(4.))
                .text_xs()
                .text_color(muted_fg)
                .child(format!("Active Style: {}", active_style.name)),
        )
        .into_any_element()
}

fn render_more_tab(
    shell: &EditorShell,
    active_style: &StyleDef,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let style_id = active_style.id.clone();
    let has_accent = active_style.decoration.left_accent_rgb.is_some();
    let has_callout = active_style.decoration.background_rgb.is_some();
    let has_border = active_style.decoration.border_rgb.is_some();
    let has_auto_num = active_style.numbering.is_some();

    let view_accent = cx.entity().clone();
    let view_bg = cx.entity().clone();
    let view_border = cx.entity().clone();
    let view_num = cx.entity().clone();

    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        // 1. Following Paragraph Style (`Enter` flow rule)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("Following Paragraph Style", fg))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("Style automatically applied when pressing Enter:"),
                )
                .child(
                    Select::new("inspector-next-style", &shell.next_style_select)
                        .w_full()
                        .size(ControlSize::Small)
                        .label("Following Paragraph Style")
                        .accessibility_id("inspector-next-style"),
                ),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // 2. Style Auto-Numbering rule
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(fg).child("Style Auto-Numbering"))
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
        .child(div().w_full().h(px(1.)).bg(border))
        // 3. Borders & Rules (optional subtle callout decorations)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("Borders & Rules", fg))
                .child(toggle_row(
                    "Left Accent Rule",
                    "more-left-accent",
                    has_accent,
                    style_id.clone(),
                    view_accent,
                    |def, on| {
                        def.decoration.left_accent_rgb = on.then_some(ChromeColors::PURPLE_ACTIVE);
                        def.decoration.left_accent_pt = if on { 3.0 } else { 0.0 };
                        sync_padding(def);
                    },
                ))
                .child(toggle_row(
                    "Subtle Background Tint",
                    "more-callout-bg",
                    has_callout,
                    style_id.clone(),
                    view_bg,
                    |def, on| {
                        def.decoration.background_rgb = on.then_some(0xf5f3ff);
                        sync_padding(def);
                    },
                ))
                .child(toggle_row(
                    "Hairline Border",
                    "more-border",
                    has_border,
                    style_id,
                    view_border,
                    |def, on| {
                        def.decoration.border_rgb = on.then_some(0xd1d5db);
                        def.decoration.border_pt = if on { 1.0 } else { 0.0 };
                        sync_padding(def);
                    },
                )),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        // 4. Local Vault Style Sets
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("Style Library Vault", fg))
                .child(
                    Button::new("vault-save-styles")
                        .w_full()
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Save current style set to local vault")
                        .child("Save Style Set to Vault")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.save_style_set_to_vault(cx);
                        })),
                )
                .when_some(shell.status_note.as_ref(), |col, note| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(rgb(ChromeColors::PURPLE_SOFT))
                            .child(note.clone()),
                    )
                })
                .children(shell.saved_style_sets.iter().cloned().map(|slug| {
                    let label = slug.clone();
                    Button::new(SharedString::from(format!("vault-load-{slug}")))
                        .w_full()
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .accessibility_label(format!("Apply style set {label}"))
                        .child(format!("Apply '{label}'"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.load_style_set_from_vault(&slug, window, cx);
                        }))
                })),
        )
        .into_any_element()
}

fn render_document_inspector(
    shell: &EditorShell,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let is_letter = (shell.document.page_setup.width_pt - PageSetup::US_LETTER.width_pt).abs() < 1.0;
    let (words, chars) = shell.document.word_and_char_count();
    let pages = shell.doc_layout.page_count();
    let view_paper = cx.entity().clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .w_full()
                .pb(px(4.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .font_weight(GpuiFontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .child("Document"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("Paper Size", fg))
                .child(
                    ButtonGroup::new("doc-paper-size-group")
                        .w_full()
                        .kind(ButtonGroupKind::Connected)
                        .size(ControlSize::Small)
                        .selection(ButtonGroupSelection::Single(Some(if is_letter {
                            0
                        } else {
                            1
                        })))
                        .accessibility_label("Paper size")
                        .items([
                            SegmentItem::new("US Letter"),
                            SegmentItem::new("A4"),
                        ])
                        .on_select(move |idx, _, cx| {
                            view_paper.update(cx, |s, cx| {
                                s.history.record(s.document.clone());
                                s.document.page_setup = if idx == 0 {
                                    PageSetup::US_LETTER
                                } else {
                                    PageSetup::A4
                                };
                                s.mark_dirty(cx);
                            });
                        }),
                ),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("Document Margins (pt)", fg))
                .child(spin_labeled_row(
                    "Top Margin",
                    "spin-margin-top",
                    &shell.margin_top_spin,
                    muted_fg,
                ))
                .child(spin_labeled_row(
                    "Bottom Margin",
                    "spin-margin-bottom",
                    &shell.margin_bottom_spin,
                    muted_fg,
                ))
                .child(spin_labeled_row(
                    "Left / Right",
                    "spin-margin-side",
                    &shell.margin_side_spin,
                    muted_fg,
                )),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(section_label("Headers & Footers", fg))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("Click any Left, Center, or Right band on the page to edit. Use {page} for automatic page numbers."),
                ),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(section_label("Starter Templates", fg))
                .children(TemplateKind::ALL.into_iter().map(|(kind, label)| {
                    Button::new(SharedString::from(format!("doc-tpl-{label}")))
                        .w_full()
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label(format!("Load {label} template"))
                        .child(label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.load_template(kind, window, cx);
                        }))
                })),
        )
        .child(div().w_full().h(px(1.)).bg(border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(section_label("Statistics", fg))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(format!("{pages} pages · {words} words · {chars} chars")),
                ),
        )
        .into_any_element()
}

/// Renders the Predictable Image Staging & Fit-Validation modal banner/panel when open.
pub fn render_image_staging_panel(
    shell: &EditorShell,
    border: Hsla,
    muted_fg: Hsla,
    fg: Hsla,
    cx: &mut Context<EditorShell>,
) -> Option<AnyElement> {
    let ImageStagingState::Staging {
        visual,
        ref caption,
        width_pt,
        height_pt,
        lock_aspect,
        align,
        budget,
        fit,
        ..
    } = shell.image_staging
    else {
        return None;
    };

    let fits = matches!(fit, FitOutcome::Fits { .. });
    let view_lock = cx.entity().clone();
    let view_align = cx.entity().clone();
    let align_idx = match align {
        TextAlign::Left | TextAlign::Justify => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
    };

    Some(
        div()
            .id("image-staging-overlay")
            .w(px(340.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(rgb(0x282830))
            .border_1()
            .border_color(if fits {
                rgb(ChromeColors::PURPLE)
            } else {
                rgb(0xf59e0b)
            })
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(GpuiFontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child("Stage & Fit Figure Before Placement"),
                    )
                    .child(
                        Button::new("img-stage-close")
                            .size(ControlSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .accessibility_label("Cancel image placement")
                            .child("×")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.dispatch_image_staging(ImageStagingEvent::Cancel, window, cx);
                            })),
                    ),
            )
            // Kind selector pills
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(ImageVisualKind::ALL.into_iter().map(|(kind, label, _)| {
                        let active = kind == visual;
                        let cap = caption.clone();
                        Button::new(SharedString::from(format!("stage-kind-{label}")))
                            .size(ControlSize::Small)
                            .variant(if active {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .accessibility_label(label)
                            .child(label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.dispatch_image_staging(
                                    ImageStagingEvent::Open {
                                        visual: kind,
                                        caption: cap.clone(),
                                        budget,
                                    },
                                    window,
                                    cx,
                                );
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div().flex_1().child(spin_labeled_row(
                            "W (pt)",
                            "stage-w-spin",
                            &shell.stage_width_spin,
                            muted_fg,
                        )),
                    )
                    .child(
                        div().flex_1().child(spin_labeled_row(
                            "H (pt)",
                            "stage-h-spin",
                            &shell.stage_height_spin,
                            muted_fg,
                        )),
                    ),
            )
            .child(
                div()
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
                                        ImageStagingEvent::SetLockAspect(
                                            next == CheckboxState::Checked,
                                        ),
                                        window,
                                        cx,
                                    );
                                });
                            })
                            .child(div().text_xs().text_color(muted_fg).child("Lock Aspect")),
                    )
                    .child(
                        ButtonGroup::new("stage-align-group")
                            .kind(ButtonGroupKind::Connected)
                            .size(ControlSize::Small)
                            .selection(ButtonGroupSelection::Single(Some(align_idx)))
                            .accessibility_label("Figure alignment")
                            .items([
                                SegmentItem::new("Left"),
                                SegmentItem::new("Center"),
                                SegmentItem::new("Right"),
                            ])
                            .on_select(move |idx, window, cx| {
                                let a = match idx {
                                    1 => TextAlign::Center,
                                    2 => TextAlign::Right,
                                    _ => TextAlign::Left,
                                };
                                view_align.update(cx, |s, cx| {
                                    s.dispatch_image_staging(
                                        ImageStagingEvent::SetAlign(a),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    ),
            )
            // Explicit fit-validation report
            .child(match fit {
                FitOutcome::Fits { .. } => div()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .bg(rgb(ChromeColors::PURPLE_ACTIVE).opacity(0.18))
                    .text_xs()
                    .text_color(rgb(ChromeColors::PURPLE_SOFT))
                    .child(format!(
                        "✓ Fits remaining page space ({width_pt:.0}×{height_pt:.0} pt ≤ {:.0}×{:.0} pt)",
                        budget.available_width_pt, budget.remaining_height_pt
                    ))
                    .into_any_element(),
                FitOutcome::NotEnoughSpace {
                    overflow_width_pt,
                    overflow_height_pt,
                    suggested_width_pt,
                    suggested_height_pt,
                } => div()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(rgb(0x78350f).opacity(0.45))
                    .border_1()
                    .border_color(rgb(0xf59e0b))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0xfde68a))
                            .child(format!(
                                "⚠ Insufficient space on page (+{overflow_width_pt:.0}w / +{overflow_height_pt:.0}h pt overflow). Suggested: {suggested_width_pt:.0}×{suggested_height_pt:.0} pt"
                            )),
                    )
                    .child(
                        Button::new("stage-shrink-to-fit")
                            .size(ControlSize::Small)
                            .variant(ButtonVariant::Primary)
                            .accessibility_label("Shrink image to fit available page space")
                            .child("Shrink to Fit Remaining Space")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.dispatch_image_staging(
                                    ImageStagingEvent::ShrinkToFit,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            })
            .child(
                div()
                    .pt(px(2.))
                    .border_t_1()
                    .border_color(border)
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        Button::new("stage-cancel-btn")
                            .size(ControlSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .accessibility_label("Cancel")
                            .child("Cancel")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.dispatch_image_staging(ImageStagingEvent::Cancel, window, cx);
                            })),
                    )
                    .child(
                        Button::new("stage-commit-btn")
                            .size(ControlSize::Small)
                            .variant(ButtonVariant::Primary)
                            .disabled(!fits)
                            .accessibility_label("Place sized figure on page")
                            .child("Place on Page")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.commit_staged_image(window, cx);
                            })),
                    ),
            )
            .into_any_element(),
    )
}

fn section_label(title: &str, fg: Hsla) -> parallax::gpui::Div {
    div()
        .text_xs()
        .font_weight(GpuiFontWeight::SEMIBOLD)
        .text_color(fg)
        .child(title.to_string())
}

fn spin_labeled_row(
    label: &str,
    id: &'static str,
    state: &parallax::gpui::Entity<parallax::widgets::SpinButtonState>,
    muted_fg: Hsla,
) -> parallax::gpui::Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .child(div().text_xs().text_color(muted_fg).child(label.to_string()))
        .child(
            div().w(px(94.)).flex_shrink_0().child(
                SpinButton::new(id, state)
                    .w_full()
                    .accessibility_label(label.to_string()),
            ),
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
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_xs()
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
