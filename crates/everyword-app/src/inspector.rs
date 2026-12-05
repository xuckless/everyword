//! Phase 2 Apple Pages-inspired Format Inspector (Styles, Studio, Templates).
//!
//! Compact, flat desktop inspector rows separated by hairline dividers — matching Apple Pages'
//! clean density rather than bulky mobile cards.

use everyword_core::{
    AutoNumbering, FontWeight, NumberingFormat, StyleDef, StyleId, TemplateKind, TextAlign,
};
use parallax::gpui::{
    AnyElement, ClickEvent, Context, FontWeight as GpuiFontWeight, Hsla, SharedString, div,
    prelude::*, px, rgb,
};
use parallax::widgets::{Button, ButtonVariant, ControlSize, Switch};

use crate::EditorShell;

/// Declarative color swatches for live style typography and accent styling.
const COLOR_SWATCHES: [(&str, u32); 6] = [
    ("Ink", 0x111827),
    ("Slate", 0x4b5563),
    ("Blue", 0x1d4ed8),
    ("Teal", 0x0f766e),
    ("Amber", 0x92400e),
    ("Crimson", 0xb91c1c),
];

/// Declarative prefix presets cycled in the Auto-Numbering section.
const PREFIX_PRESETS: [(&str, &str); 4] = [
    ("Q", ". "),
    ("Step ", ": "),
    ("AI-", " · "),
    ("Section ", ": "),
];

/// Declarative font weight cycle table.
const WEIGHT_CYCLE: [(FontWeight, &str); 4] = [
    (FontWeight::Regular, "Regular"),
    (FontWeight::Medium, "Medium"),
    (FontWeight::SemiBold, "SemiBold"),
    (FontWeight::Bold, "Bold"),
];

/// Declarative numbering format cycle table.
const FORMAT_CYCLE: [(NumberingFormat, &str); 4] = [
    (NumberingFormat::Decimal, "1, 2, 3"),
    (NumberingFormat::UpperAlpha, "A, B, C"),
    (NumberingFormat::LowerAlpha, "a, b, c"),
    (NumberingFormat::UpperRoman, "I, II, III"),
];

pub fn render_styles_tab(
    shell: &EditorShell,
    muted_fg: Hsla,
    primary: Hsla,
    border: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let can_delete = shell
        .document
        .styles
        .get(&shell.selected_style)
        .is_some_and(|s| !s.built_in);

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        // Compact single-row action strip
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .pb(px(8.))
                .border_b_1()
                .border_color(border)
                .child(
                    Button::new("create-custom-style")
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Primary)
                        .accessibility_label("Create a new custom style from current selection")
                        .child("+ Style")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.create_custom_style_from_selection(cx);
                        })),
                )
                .child(
                    Button::new("save-style-set-vault")
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Save current Style Set to local vault")
                        .child("Save Set")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.save_style_set_to_vault(cx);
                        })),
                )
                .when(can_delete, |row| {
                    row.child(
                        Button::new("delete-custom-style")
                            .size(ControlSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .accessibility_label("Delete selected custom style")
                            .child("Del")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.delete_selected_custom_style(cx);
                            })),
                    )
                }),
        )
        .when_some(shell.status_note.as_ref(), |col, note| {
            col.child(div().text_xs().text_color(primary).child(note.clone()))
        })
        // Apple Pages-style compact paragraph style rows
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(shell.document.styles.iter().map(|style| {
                    let id = style.id.clone();
                    let is_selected = shell.selected_style == id;
                    let flow = style
                        .next_style
                        .as_ref()
                        .map(|next| format!("→ {}", next.as_str()))
                        .unwrap_or_default();
                    let row_id = SharedString::from(format!("style-row-{}", id.as_str()));

                    div()
                        .id(row_id)
                        .w_full()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(is_selected, |el| {
                            el.bg(primary.opacity(0.16))
                                .border_1()
                                .border_color(primary.opacity(0.45))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select_and_apply_style(id.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(if is_selected {
                                    GpuiFontWeight::SEMIBOLD
                                } else {
                                    GpuiFontWeight::NORMAL
                                })
                                .when(is_selected, |el| el.text_color(primary))
                                .child(style.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(flow),
                        )
                })),
        )
        .into_any_element()
}

pub fn render_studio_tab(
    shell: &EditorShell,
    muted_fg: Hsla,
    border: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    let Some(style) = shell.document.styles.get(&shell.selected_style).cloned() else {
        return div()
            .text_xs()
            .text_color(muted_fg)
            .child("Select a style to edit.")
            .into_any_element();
    };

    let style_id = style.id.clone();
    let weight_label = WEIGHT_CYCLE
        .iter()
        .find(|(w, _)| *w == style.font_weight)
        .map(|(_, l)| *l)
        .unwrap_or("Regular");
    let next_flow_label = style
        .next_style
        .as_ref()
        .map(|id| id.as_str().to_string())
        .unwrap_or_else(|| "Same".to_string());
    let has_numbering = style.numbering.is_some();
    let resets_on_h1 = style
        .numbering
        .as_ref()
        .is_some_and(|n| n.reset_on.as_ref() == Some(&StyleId::new("heading-1")));
    let has_accent = style.decoration.left_accent_rgb.is_some();
    let has_callout_bg = style.decoration.background_rgb.is_some();
    let has_border = style.decoration.border_rgb.is_some();

    let view_num = cx.entity().clone();
    let view_reset = cx.entity().clone();
    let view_accent = cx.entity().clone();
    let view_bg = cx.entity().clone();
    let view_border = cx.entity().clone();

    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        // Header row
        .child(
            div()
                .pb(px(6.))
                .border_b_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_sm().font_weight(GpuiFontWeight::SEMIBOLD).child(style.name.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(format!("{:.0} pt · {weight_label}", style.font_size_pt)),
                ),
        )
        // Font section (flat Apple Pages style)
        .child(
            div()
                .pb(px(8.))
                .border_b_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(muted_fg).child("Font"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            Button::new("font-size-down")
                                .size(ControlSize::Small)
                                .variant(ButtonVariant::Secondary)
                                .accessibility_label("Decrease font size")
                                .child("A−")
                                .on_click(cx.listener({
                                    let id = style_id.clone();
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.mutate_style(&id, window, cx, |def| {
                                            def.font_size_pt = (def.font_size_pt - 1.0).max(8.0);
                                        });
                                    }
                                })),
                        )
                        .child(
                            Button::new("font-size-up")
                                .size(ControlSize::Small)
                                .variant(ButtonVariant::Secondary)
                                .accessibility_label("Increase font size")
                                .child("A+")
                                .on_click(cx.listener({
                                    let id = style_id.clone();
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.mutate_style(&id, window, cx, |def| {
                                            def.font_size_pt = (def.font_size_pt + 1.0).min(48.0);
                                        });
                                    }
                                })),
                        )
                        .child(
                            Button::new("cycle-weight")
                                .size(ControlSize::Small)
                                .variant(ButtonVariant::Ghost)
                                .accessibility_label("Cycle font weight")
                                .child(weight_label)
                                .on_click(cx.listener({
                                    let id = style_id.clone();
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.mutate_style(&id, window, cx, |def| {
                                            let idx = WEIGHT_CYCLE
                                                .iter()
                                                .position(|(w, _)| *w == def.font_weight)
                                                .unwrap_or(0);
                                            def.font_weight =
                                                WEIGHT_CYCLE[(idx + 1) % WEIGHT_CYCLE.len()].0;
                                        });
                                    }
                                })),
                        ),
                )
                // Alignment row
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(
                            [
                                (TextAlign::Left, "Left"),
                                (TextAlign::Center, "Center"),
                                (TextAlign::Right, "Right"),
                            ]
                            .into_iter()
                            .map(|(align, label)| {
                                let active = style.align == align;
                                let id = style_id.clone();
                                Button::new(SharedString::from(format!("align-{label}")))
                                    .size(ControlSize::Small)
                                    .variant(if active {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .accessibility_label(format!("Align {label}"))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.mutate_style(&id, window, cx, |def| def.align = align);
                                    }))
                            }),
                        ),
                )
                // Color swatches
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(COLOR_SWATCHES.into_iter().map(|(label, hex)| {
                            let id = style_id.clone();
                            let active = style.text_rgb == hex;
                            div()
                                .id(SharedString::from(format!("swatch-{label}")))
                                .w(px(20.))
                                .h(px(20.))
                                .rounded(px(10.))
                                .bg(rgb(hex))
                                .cursor_pointer()
                                .border_2()
                                .border_color(if active { rgb(0xffffff).into() } else { border })
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.mutate_style(&id, window, cx, |def| def.text_rgb = hex);
                                }))
                        })),
                ),
        )
        // Flow rule section
        .child(
            div()
                .pb(px(8.))
                .border_b_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(muted_fg).child("Following Style"))
                        .child(div().text_xs().child(format!("Enter → {next_flow_label}"))),
                )
                .child(
                    Button::new("cycle-next-flow")
                        .size(ControlSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Cycle next block style")
                        .child("Change")
                        .on_click(cx.listener({
                            let id = style_id.clone();
                            move |this, _: &ClickEvent, window, cx| {
                                this.cycle_next_style(&id, window, cx);
                            }
                        })),
                ),
        )
        // Auto-numbering section
        .child(
            div()
                .pb(px(8.))
                .border_b_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(muted_fg).child("Auto-Numbering"))
                        .child(Switch::new("toggle-numbering").checked(has_numbering).on_change({
                            let id = style_id.clone();
                            move |checked, _, window, cx| {
                                view_num.update(cx, |this, cx| {
                                    this.mutate_style(&id, window, cx, |def| {
                                        def.numbering = if checked {
                                            Some(AutoNumbering {
                                                counter: def.id.as_str().to_string(),
                                                prefix: "Q".to_string(),
                                                suffix: ". ".to_string(),
                                                format: NumberingFormat::Decimal,
                                                reset_on: Some(StyleId::new("heading-1")),
                                            })
                                        } else {
                                            None
                                        };
                                    });
                                });
                            }
                        })),
                )
                .when_some(style.numbering.clone(), |col, rule| {
                    let fmt_label = FORMAT_CYCLE
                        .iter()
                        .find(|(f, _)| *f == rule.format)
                        .map(|(_, l)| *l)
                        .unwrap_or("1, 2, 3");
                    col.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("cycle-prefix")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .accessibility_label("Cycle numbering prefix")
                                    .child(rule.format_label(1))
                                    .on_click(cx.listener({
                                        let id = style_id.clone();
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.mutate_style(&id, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    let idx = PREFIX_PRESETS
                                                        .iter()
                                                        .position(|(p, _)| *p == num.prefix)
                                                        .unwrap_or(0);
                                                    let (p, s) = PREFIX_PRESETS
                                                        [(idx + 1) % PREFIX_PRESETS.len()];
                                                    num.prefix = p.to_string();
                                                    num.suffix = s.to_string();
                                                }
                                            });
                                        }
                                    })),
                            )
                            .child(
                                Button::new("cycle-format")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Cycle numbering format")
                                    .child(fmt_label)
                                    .on_click(cx.listener({
                                        let id = style_id.clone();
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.mutate_style(&id, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    let idx = FORMAT_CYCLE
                                                        .iter()
                                                        .position(|(f, _)| *f == num.format)
                                                        .unwrap_or(0);
                                                    num.format =
                                                        FORMAT_CYCLE[(idx + 1) % FORMAT_CYCLE.len()].0;
                                                }
                                            });
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(muted_fg).child("Reset on Heading 1"))
                            .child(Switch::new("toggle-reset-h1").checked(resets_on_h1).on_change(
                                {
                                    let id = style_id.clone();
                                    move |checked, _, window, cx| {
                                        view_reset.update(cx, |this, cx| {
                                            this.mutate_style(&id, window, cx, |def| {
                                                if let Some(num) = &mut def.numbering {
                                                    num.reset_on = checked
                                                        .then(|| StyleId::new("heading-1"));
                                                }
                                            });
                                        });
                                    }
                                },
                            )),
                    )
                }),
        )
        // Block decoration toggles
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(muted_fg).child("Decoration"))
                .child(decoration_toggle_row(
                    "Left Accent Bar",
                    "toggle-accent",
                    has_accent,
                    style_id.clone(),
                    view_accent,
                    |def, on| {
                        def.decoration.left_accent_rgb = on.then_some(def.text_rgb);
                        def.decoration.left_accent_pt = if on { 3.0 } else { 0.0 };
                        sync_padding(def);
                    },
                ))
                .child(decoration_toggle_row(
                    "Callout Tint",
                    "toggle-callout-bg",
                    has_callout_bg,
                    style_id.clone(),
                    view_bg,
                    |def, on| {
                        def.decoration.background_rgb = on.then_some(0xeff6ff);
                        sync_padding(def);
                    },
                ))
                .child(decoration_toggle_row(
                    "Border",
                    "toggle-border",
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
        .into_any_element()
}

pub fn render_templates_tab(
    shell: &EditorShell,
    muted_fg: Hsla,
    border: Hsla,
    cx: &mut Context<EditorShell>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .pb(px(8.))
                .border_b_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(muted_fg).child("Document Templates"))
                .children(TemplateKind::ALL.into_iter().map(|(kind, label)| {
                    div()
                        .id(SharedString::from(format!("tpl-{label}")))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.load_template(kind, window, cx);
                        }))
                        .child(div().text_sm().child(label))
                        .child(div().text_xs().text_color(muted_fg).child("Load"))
                })),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_xs().font_weight(GpuiFontWeight::SEMIBOLD).text_color(muted_fg).child("Saved Vault Style Sets"))
                .child(if shell.saved_style_sets.is_empty() {
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("No saved sets yet (Styles → Save Set).")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(shell.saved_style_sets.iter().cloned().map(|slug| {
                            let display = slug.clone();
                            div()
                                .id(SharedString::from(format!("vault-set-{slug}")))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.load_style_set_from_vault(&slug, window, cx);
                                }))
                                .child(div().text_sm().child(display))
                                .child(div().text_xs().text_color(muted_fg).child("Apply"))
                        }))
                        .into_any_element()
                }),
        )
        .into_any_element()
}

fn decoration_toggle_row(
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
        .child(div().text_xs().child(label))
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
