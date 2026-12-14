//! The inspector (`chrome.tsx`'s `FormatPanel` and `DocumentPanel`) and the figure sheet (`Staging`),
//! built from the design's widget vocabulary in `ui.rs`. What the design does not draw (highlight,
//! emphasis, lists, outline, drop cap, code blocks, style sets, templates) uses the same widgets.

use std::rc::Rc;

use everyword_core::{
    AutoNumbering, BAND_FIELDS, BlockKind, DiagnosticKind, EditGroup, FitOutcome, ImageStagingEvent,
    ImageStagingState, ImageVisualKind, ListKind, ModelPackId, ModelPackState, NumberingFormat, PageSetup,
    SpaceBudget, StyleDef, StyleId, TemplateKind, TextAlign, model_pack_spec,
};
use parallax::gpui::{
    AnyElement, App, ClipboardItem, ClickEvent, Entity, Role, SharedString, Window, canvas, div, prelude::*, px,
};
use parallax::motion::{AnimateExt as _, Chain as _};
use parallax::widgets::{ScrollView, ScrollbarMode, Scrollbars};

use everyword_store::{browser_filter, format_unix};

use crate::icons::IconGlyph;
use crate::motion::row_in;
use crate::theme::{ChromeColors, Grid, float_glass, palette};
use crate::ui::{
    Btn, Kind, Seg, Slider, Swatches, Tile, col, cols, empty, fit_status, group, pair, row, row_ctl, section,
    disclosure, select, stepper, swap, toggle, toggles, value,
};
use crate::{Anchors, EditorShell, FormatTab, InspectorMode};

/// `store.ts`'s `INKS`: the text colours.
const INKS: [u32; 8] = [0x111827, 0x4b5563, 0x7656fa, 0x2563eb, 0x0f766e, 0xb45309, 0xbe123c, 0x9a9ba5];

/// Highlights: none, then marker colours readable under ink.
const HIGHLIGHTS: [Option<u32>; 5] = [None, Some(0xfef08a), Some(0xbbf7d0), Some(0xbfdbfe), Some(0xfbcfe8)];

/// `chrome.tsx`'s `PREFIXES`, each with the suffix it takes.
pub(crate) const PREFIXES: [(&str, &str); 4] = [("Q", ". "), ("Step ", ": "), ("Note ", " · "), ("Section ", ": ")];

pub(crate) const NUMBER_FORMATS: [(NumberingFormat, &str); 4] = [
    (NumberingFormat::Decimal, "1, 2, 3"),
    (NumberingFormat::UpperAlpha, "A, B, C"),
    (NumberingFormat::LowerAlpha, "a, b, c"),
    (NumberingFormat::UpperRoman, "I, II, III"),
];

pub(crate) const FIGURE_KINDS: [(ImageVisualKind, &str); 3] = [
    (ImageVisualKind::CircuitSchematic, "Schematic"),
    (ImageVisualKind::ArchitectureDiagram, "Diagram"),
    (ImageVisualKind::WaveformPlot, "Waveform"),
];

/// The narrowest a figure gets (`Slider min={160}` px, in points).
pub(crate) const FIGURE_MIN_W: f32 = 120.0;

/// Where a paragraph style sits in the navigator's outline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutlineLevel {
    /// In ink: the title and first-level headings.
    Top,
    /// Indented: second-level headings and questions.
    Nested,
}


const ALIGNS: [(TextAlign, IconGlyph, &str); 4] = [
    (TextAlign::Left, IconGlyph::AlignLeft, "Align left"),
    (TextAlign::Center, IconGlyph::AlignCenter, "Align center"),
    (TextAlign::Right, IconGlyph::AlignRight, "Align right"),
    (TextAlign::Justify, IconGlyph::AlignJustify, "Justify"),
];

/// A decoration toggle: label, whether `def` has it, and how to turn it on or off (with the inset
/// it brings when the paragraph has none).
type Decoration = (&'static str, fn(&StyleDef) -> bool, fn(&mut StyleDef, bool));

const DECORATIONS: [Decoration; 3] = [
    ("Accent bar", |d| d.decoration.left_accent_rgb.is_some(), |d, on| {
        d.decoration.left_accent_rgb = on.then_some(ChromeColors::PAPER_RULE);
        d.decoration.left_accent_pt = if on { 3.0 } else { 0.0 };
        inset_for(d, on, 14.0);
    }),
    ("Tinted surface", |d| d.decoration.background_rgb.is_some(), |d, on| {
        d.decoration.background_rgb = on.then_some(ChromeColors::PAPER_WELL);
        inset_for(d, on, 12.0);
    }),
    ("Outline", |d| d.decoration.border_rgb.is_some(), |d, on| {
        d.decoration.border_rgb = on.then_some(ChromeColors::PAPER_RULE);
        d.decoration.border_pt = if on { 1.0 } else { 0.0 };
        inset_for(d, on, 12.0);
    }),
];

/// A decoration switched on gives an uninset paragraph `inset`; the last one switched off takes it away.
fn inset_for(def: &mut StyleDef, on: bool, inset: f32) {
    let decorated = def.decoration.left_accent_rgb.is_some()
        || def.decoration.background_rgb.is_some()
        || def.decoration.border_rgb.is_some();
    if on && def.decoration.padding_pt == 0.0 {
        def.decoration.padding_pt = inset;
    } else if !decorated {
        def.decoration.padding_pt = 0.0;
    }
}

/// The inspector's body for `mode`; switching panels overlaps the old one leaving with the new arriving.
pub fn render_inspector(mode: InspectorMode, view: Entity<EditorShell>) -> AnyElement {
    swap("inspector-swap", format!("inspector-{mode:?}"), move |window, cx| match mode {
        InspectorMode::Format => format_panel(view.clone(), window, cx),
        InspectorMode::Document => document_panel(view.clone(), cx),
    })
    .into_any_element()
}

/// Sections one `INSPECTOR_SECTION_GAP` apart, swiping in together as one panel motion.
fn sections(id: &'static str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_SECTION_GAP))
        .children(children.into_iter().enumerate().map(|(i, child)| {
            div().child(child).animate(SharedString::from(format!("{id}-{i}"))).add_effects(row_in(i))
        }))
        .into_any_element()
}

/// Runs `f` on the editor from a widget callback.
fn on_shell(
    view: &Entity<EditorShell>,
    f: impl Fn(&mut EditorShell, &mut Window, &mut parallax::gpui::Context<EditorShell>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let view = view.clone();
    move |_, window, cx| view.update(cx, |this, cx| f(this, window, cx))
}

/// A toggle bound to a paragraph style property.
fn style_toggle(
    id: &'static str,
    label: &'static str,
    on: bool,
    style: StyleId,
    view: &Entity<EditorShell>,
    apply: fn(&mut StyleDef, bool),
) -> AnyElement {
    let view = view.clone();
    toggle(id, on, label, move |on, window, cx| {
        let style = style.clone();
        view.update(cx, |this, cx| this.mutate_style(&style, window, cx, |def| apply(def, on)));
    })
    .into_any_element()
}

fn format_panel(view: Entity<EditorShell>, window: &mut Window, cx: &mut App) -> AnyElement {
    let shell = view.read(cx);
    let kind = shell.document.blocks.get(shell.sel_head.block_idx).map(|b| b.kind.clone());
    match kind {
        Some(BlockKind::Image(ref img)) => figure_section(&view, img.clone(), shell.empty_page_budget(), cx),
        Some(BlockKind::Table(table)) => table_section(&view, table.header_row, cx),
        Some(BlockKind::Code(code)) => sections(
            "code",
            vec![section(cx, "Code")
                .child(row(cx, "Language", value(code.language.clone())))
                .child(toggle("code-line-numbers", code.show_line_numbers, "Line numbers", {
                    let view = view.clone();
                    move |on, _, cx| view.update(cx, |this, cx| this.mutate_active_code(cx, |c| c.show_line_numbers = on))
                }))
                .child(
                    Btn::new("code-copy", Kind::Well)
                        .icon(IconGlyph::Copy)
                        .label("Copy code")
                        .wide()
                        .on_click(on_shell(&view, |this, _, cx| {
                            let idx = this.sel_head.block_idx;
                            let text = this.document.blocks.get(idx).map(|b| b.plain_text()).unwrap_or_default();
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            this.note("Copied code block", cx);
                        })),
                )
                .into_any_element()],
        ),
        Some(BlockKind::Checklist(list)) => {
            let items: Vec<AnyElement> = list
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let block_idx = shell.sel_head.block_idx;
                    let view = view.clone();
                    row(
                        cx,
                        if item.text.is_empty() { "(empty item)".to_string() } else { item.text.clone() },
                        row_ctl(toggle(
                        SharedString::from(format!("checklist-item-{i}")),
                        item.done,
                        "Mark done",
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit(EditGroup::Discrete, cx, |d| {
                                    if let Some(BlockKind::Checklist(list)) =
                                        d.blocks.get_mut(block_idx).map(|b| &mut b.kind)
                                        && let Some(entry) = list.items.get_mut(i)
                                    {
                                        entry.done = on;
                                    }
                                });
                            })
                        },
                    )))
                    .into_any_element()
                })
                .collect();
            sections("checklist", vec![section(cx, "Checklist").children(items).into_any_element()])
        }
        Some(BlockKind::Math(math)) => sections(
            "math",
            vec![section(cx, "Equation")
                .child(toggle("math-display", math.display, "Display (centred, own line)", {
                    let view = view.clone();
                    let block_idx = shell.sel_head.block_idx;
                    move |on, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit(EditGroup::Discrete, cx, |d| {
                                if let Some(BlockKind::Math(m)) = d.blocks.get_mut(block_idx).map(|b| &mut b.kind) {
                                    m.display = on;
                                }
                            });
                        })
                    }
                }))
                .into_any_element()],
        ),
        Some(BlockKind::TableOfContents(ref toc)) => {
            let toc_view = view.clone();
            let toc_block_idx = shell.sel_head.block_idx;
            sections(
                "toc",
                vec![section(cx, "Table of Contents")
                    .child(
                        Seg::new(
                            "toc-depth",
                            "Heading levels",
                            ["1", "2", "3"].map(|label| (label, None)),
                            Some(usize::from(toc.max_level.clamp(1, 3) - 1)),
                        )
                        .on_change(move |ix, _, cx| {
                            toc_view.update(cx, |this, cx| {
                                this.edit(EditGroup::Discrete, cx, |d| {
                                    if let Some(BlockKind::TableOfContents(t)) =
                                        d.blocks.get_mut(toc_block_idx).map(|b| &mut b.kind)
                                    {
                                        t.max_level = (ix as u8 + 1).min(3);
                                    }
                                });
                            })
                        })
                        .build(true),
                    )
                    .child(toggle("toc-pages", toc.show_page_numbers, "Page numbers", {
                        let view = view.clone();
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit(EditGroup::Discrete, cx, |d| {
                                    if let Some(BlockKind::TableOfContents(t)) =
                                        d.blocks.get_mut(toc_block_idx).map(|b| &mut b.kind)
                                    {
                                        t.show_page_numbers = on;
                                    }
                                });
                            })
                        }
                    }))
                    .into_any_element()],
            )
        }
        Some(BlockKind::Paragraph { .. }) => paragraph_panel(view, window, cx),
        Some(BlockKind::Divider) | None => empty(cx, "Select a paragraph to edit its style.").into_any_element(),
    }
}

fn figure_section(view: &Entity<EditorShell>, img: everyword_core::ImageBlock, page: SpaceBudget, cx: &App) -> AnyElement {
    let kind_select = view.read(cx).figure_kind_select.clone();
    let max = page.available_width_pt.floor();
    let width = img.display_width_pt.min(max);
    let crop = img.crop.clamped();
    let page_break_view = view.clone();
    let mut crop_controls: Vec<AnyElement> = Vec::new();
    for (id, label, frac) in [
        ("left", "Crop left", crop.left),
        ("top", "Crop top", crop.top),
        ("width", "Crop width", crop.width),
        ("height", "Crop height", crop.height),
    ] {
        let slider_view = view.clone();
        let base = crop;
        let pct = (frac * 100.0).round();
        crop_controls.push(row(cx, label, value(format!("{pct}%"))).into_any_element());
        crop_controls.push(
            Slider::new(
                SharedString::from(format!("figure-crop-{id}")),
                SharedString::from(format!("{label} percent")),
                frac * 100.0,
                (2.0, 100.0),
                move |v, _, cx| {
                    slider_view.update(cx, |this, cx| {
                        this.mutate_active_image(EditGroup::Adjusting, cx, |im| {
                            let mut c = base;
                            match id {
                                "left" => c.left = v / 100.0,
                                "top" => c.top = v / 100.0,
                                "width" => c.width = v / 100.0,
                                _ => c.height = v / 100.0,
                            }
                            im.crop = c.clamped();
                        });
                    })
                },
            )
            .into_any_element(),
        );
    }
    let resize = view.clone();
    sections(
        "figure",
        vec![
            section(cx, "Figure")
                .child(row(cx, "Width", value(format!("{} pt", width.round()))))
                .child(Slider::new("figure-width", "Figure width", width, (FIGURE_MIN_W, max), move |w, _, cx| {
                    resize.update(cx, |this, cx| this.resize_active_image(w, cx));
                }))
                .child(row(cx, "Kind", row_ctl(select("figure-kind", &kind_select, "Figure kind"))))
                .child(toggle("figure-page-break", img.page_break_before, "Start on new page", move |on, _, cx| {
                    page_break_view.update(cx, |this, cx| this.mutate_active_image(EditGroup::Discrete, cx, |im| im.page_break_before = on));
                }))
                .children(crop_controls)
                .into_any_element(),
        ],
    )
}

fn table_section(view: &Entity<EditorShell>, header_row: bool, cx: &App) -> AnyElement {
    let shell = view.read(cx);
    let (rows, columns) = (shell.table_rows_spin.clone(), shell.table_cols_spin.clone());
    let header = view.clone();
    sections(
        "table",
        vec![
            section(cx, "Table")
                .child(cols([
                    col(cx, "Rows", stepper("table-rows", &rows, "Rows")),
                    col(cx, "Columns", stepper("table-columns", &columns, "Columns")),
                ]))
                .child(toggle("table-header-row", header_row, "Header row", move |on, _, cx| {
                    header.update(cx, |this, cx| this.mutate_active_table(cx, |t| t.header_row = on));
                }))
                .into_any_element(),
        ],
    )
}

fn paragraph_panel(view: Entity<EditorShell>, _window: &mut Window, cx: &mut App) -> AnyElement {
    let shell = view.read(cx);
    let (tab, style_select) = (shell.format_tab, shell.style_select.clone());
    let set_tab = view.clone();
    let tabs = Seg::new(
        "format-tabs",
        "Format",
        FormatTab::ALL.map(|(_, label)| (label, None)),
        Some(tab.index()),
    )
    .on_change(move |ix, _, cx| {
        set_tab.update(cx, |this, cx| {
            this.format_tab = FormatTab::from_index(ix);
            cx.notify();
        });
    })
    .build(true);
    div()
        .flex()
        .flex_col()
        .child(div().flex().mb(px(Grid::INSPECTOR_ROW_GAP)).child(select("paragraph-style", &style_select, "Paragraph style")))
        .child(tabs)
        .child(div().pt(px(Grid::INSPECTOR_SECTION_GAP)).child(swap("format-tab-swap", format!("tab-{tab:?}"), move |window, cx| {
            match tab {
                FormatTab::Style => style_tab(&view, window, cx),
                FormatTab::Layout => layout_tab(&view, cx),
                FormatTab::More => more_tab(&view, window, cx),
            }
        })))
        .into_any_element()
}

/// The paragraph's style and the text format at the caret.
fn active_style(shell: &EditorShell) -> StyleDef {
    shell.document.styles.get(&shell.selected_style).cloned().unwrap_or_else(StyleDef::body)
}

fn style_tab(view: &Entity<EditorShell>, window: &mut Window, cx: &mut App) -> AnyElement {
    let shell = view.read(cx);
    let style = active_style(shell);
    let fmt = shell.effective_typing_format();
    let serif = shell.fonts.serif.clone();
    let align = shell.document.effective_align(shell.sel_head.block_idx);
    let (family, size, weight, emphasis) = (
        shell.font_family_select.clone(),
        shell.font_size_spin.clone(),
        shell.font_weight_select.clone(),
        shell.char_style_select.clone(),
    );
    let (line, before, after, list) = (
        shell.line_height_spin.clone(),
        shell.space_before_spin.clone(),
        shell.space_after_spin.clone(),
        shell.list_kind_select.clone(),
    );
    // Pages' spacing rows: a short stepper, so the longer labels keep one line.
    let short = |stepper: parallax::widgets::SpinButton| div().flex().w(px(Grid::PAIR_STEPPER_W)).child(stepper);
    // A list item's level: out and in a step.
    let levels = [(-1, IconGlyph::Outdent, "Outdent"), (1, IconGlyph::Indent, "Indent")].map(|(by, icon, label)| {
        Btn::new(SharedString::from(format!("indent-{label}")), Kind::Well)
            .icon(icon)
            .title(label)
            .wide()
            .on_click(on_shell(view, move |this, window, cx| this.adjust_paragraph_indent(by, window, cx)))
            .into_any_element()
    });
    let ink = fmt.text_rgb.unwrap_or(style.text_rgb);

    let flip = view.clone();
    let formats = toggles(
        "text-format",
        "Text format",
        crate::SELBAR.map(|(flag, glyph_text, title)| {
            parallax::widgets::SegmentItem::new(title).content(crate::format_glyph(cx, flag, glyph_text, serif.clone()))
        }),
        crate::SELBAR.iter().enumerate().filter(|(_, (flag, ..))| fmt.has(*flag)).map(|(ix, _)| ix).collect(),
    )
    .on_select(move |ix, window, cx| {
        if let Some(&(flag, ..)) = crate::SELBAR.get(ix) {
            flip.update(cx, |this, cx| this.toggle_format_on_active(flag, window, cx));
        }
    });
    let pick_ink = view.clone();
    let inks = Swatches::new("text-colour", "Text colour", INKS.map(Some), Some(Some(ink)), move |hex, window, cx| {
        let Some(hex) = hex else { return };
        pick_ink.update(cx, |this, cx| {
            let (start, end) = this.ordered_selection();
            if start < end {
                this.apply_char_format(EditGroup::Discrete, window, cx, |f| f.text_rgb = Some(hex));
            } else {
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| def.text_rgb = hex);
            }
        });
    });
    let pick_highlight = view.clone();
    let highlights = Swatches::new("highlight", "Highlight", HIGHLIGHTS, Some(fmt.highlight_rgb), move |hex, window, cx| {
        pick_highlight.update(cx, |this, cx| {
            this.apply_char_format(EditGroup::Discrete, window, cx, |f| f.highlight_rgb = hex);
        });
    });
    let set_align = view.clone();
    let aligns = Seg::new(
        "paragraph-alignment",
        "Paragraph alignment",
        ALIGNS.map(|(_, icon, title)| (title, Some(icon))),
        ALIGNS.iter().position(|(a, ..)| *a == align),
    )
    .hide_text(true)
    .on_change(move |ix, window, cx| {
        if let Some(&(a, ..)) = ALIGNS.get(ix) {
            set_align.update(cx, |this, cx| this.apply_paragraph_align(a, window, cx));
        }
    })
    .build(true);
    sections(
        "style-tab",
        vec![
            section(cx, "Font")
                .child(pair(
                    select("font-family", &family, "Font family"),
                    stepper("font-size", &size, "Font size in points"),
                    Some(Grid::PAIR_STEPPER_W),
                ))
                .child(select("font-weight", &weight, "Font weight"))
                .child(formats)
                .child(inks)
                .child(col(cx, "Highlight", highlights))
                .child(row(cx, "Emphasis", row_ctl(select("emphasis", &emphasis, "Emphasis"))))
                .into_any_element(),
            section(cx, "Alignment")
                .child(aligns)
                .into_any_element(),
            // From here down, Pages' Text inspector: Spacing, Bullets & Lists (its list in the header,
            // its levels inside), then Drop Cap.
            disclosure(
                "spacing",
                "Spacing",
                true,
                None,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(Grid::INSPECTOR_ROW_GAP))
                    .child(row(cx, "Lines", short(stepper("line-height", &line, "Line spacing in lines"))))
                    .child(row(cx, "Before paragraph", short(stepper("space-before", &before, "Space before paragraph"))))
                    .child(row(cx, "After paragraph", short(stepper("space-after", &after, "Space after paragraph")))),
                window,
                cx,
            )
            .into_any_element(),
            disclosure(
                "bullets-and-lists",
                "Bullets & Lists",
                false,
                Some(select("list-kind", &list, "List").into_any_element()),
                row(cx, "Level", row_ctl(group(levels))),
                window,
                cx,
            )
            .into_any_element(),
            style_toggle("drop-cap", "Drop cap", style.drop_cap, style.id.clone(), view, |d, on| d.drop_cap = on),
        ],
    )
}

fn layout_tab(view: &Entity<EditorShell>, cx: &mut App) -> AnyElement {
    let shell = view.read(cx);
    let style = active_style(shell);
    let (first, inset) = (shell.indent_pt_spin.clone(), shell.padding_pt_spin.clone());
    let decorations: Vec<AnyElement> = DECORATIONS
        .iter()
        .map(|&(label, has, apply)| style_toggle(label, label, has(&style), style.id.clone(), view, apply))
        .collect();
    sections(
        "layout-tab",
        vec![
            section(cx, "Indents")
                .child(cols([
                    col(cx, "First line", stepper("first-line-indent", &first, "First line indent")),
                    col(cx, "Inset", stepper("block-inset", &inset, "Block inset")),
                ]))
                .into_any_element(),
            section(cx, "Decoration").children(decorations).into_any_element(),
        ],
    )
}

fn more_tab(view: &Entity<EditorShell>, window: &mut Window, cx: &mut App) -> AnyElement {
    let shell = view.read(cx);
    let style = active_style(shell);
    let (next, prefix, format) =
        (shell.next_style_select.clone(), shell.prefix_select.clone(), shell.number_format_select.clone());
    let sets = shell.saved_style_sets.clone();
    let numbered = style.numbering.is_some();
    let mut numbering = section(cx, "Numbering").child(style_toggle(
        "Number each",
        "Number each",
        numbered,
        style.id.clone(),
        view,
        |def, on| {
            def.numbering = on.then(|| AutoNumbering {
                counter: def.id.as_str().to_string(),
                prefix: "Q".to_string(),
                suffix: ". ".to_string(),
                format: NumberingFormat::Decimal,
                reset_on: Some(StyleId::new("heading-1")),
            });
            def.list_kind = if on { ListKind::CustomStyle } else { ListKind::None };
        },
    ));
    if numbered {
        numbering = numbering
            .child(row(cx, "Prefix", row_ctl(select("numbering-prefix", &prefix, "Numbering prefix"))))
            .child(row(cx, "Format", row_ctl(select("numbering-format", &format, "Numbering format"))));
    }
    let set_rows: Vec<AnyElement> = sets
        .into_iter()
        .map(|slug| {
            let id = SharedString::from(format!("style-set-{slug}"));
            let load = slug.clone();
            Btn::new(id, Kind::Ghost)
                .label(slug)
                .wide()
                .on_click(on_shell(view, move |this, window, cx| this.load_style_set_from_vault(&load, window, cx)))
                .into_any_element()
        })
        .collect();
    // Writing: engine choice, live diagnostics with one-click fixes, speech, and the
    // downloadable local-model packs (all backed by `crate::language` + the core rules).
    let backend = shell.grammar_backend;
    let set_backend = view.clone();
    let engine = Seg::new(
        "grammar-engine",
        "Grammar engine",
        crate::language::GrammarBackend::ALL.map(|b| (b.label(), None)),
        Some(backend.index()),
    )
    .on_change(move |ix, _, cx| {
        set_backend.update(cx, |this, cx| {
            this.set_grammar_backend(crate::language::GrammarBackend::from_index(ix), cx)
        });
    })
    .build(true);
    let diag_count = shell.diagnostics.len();
    let mut diag_rows: Vec<AnyElement> = shell
        .diagnostics
        .iter()
        .take(6)
        .enumerate()
        .flat_map(|(ix, diagnostic)| {
            let flagged = diagnostic.flagged_text(&shell.document);
            let suggestion = diagnostic.suggestions.first().cloned().unwrap_or_default();
            let fix = Btn::new(
                SharedString::from(format!("fix-diagnostic-{ix}")),
                Kind::Well,
            )
            .label(format!("{flagged} → {suggestion}"))
            .title(format!(
                "{}: {}. Fix with {suggestion}",
                diagnostic.kind.label(),
                diagnostic.message
            ))
            .wide()
            .on_click(on_shell(view, move |this, window, cx| {
                this.apply_diagnostic_fix(ix, window, cx)
            }))
            .into_any_element();
            let mut rows = vec![fix];
            if diagnostic.kind == DiagnosticKind::Spell {
                rows.push(
                    Btn::new(SharedString::from(format!("learn-word-{ix}")), Kind::Ghost)
                        .label(format!("Learn “{flagged}”"))
                        .title(format!("Add “{flagged}” to your dictionary"))
                        .wide()
                        .on_click(on_shell(view, move |this, _, cx| {
                            this.learn_diagnostic_word(ix, cx)
                        }))
                        .into_any_element(),
                );
            }
            rows
        })
        .collect();
    if diag_rows.is_empty() {
        diag_rows.push(
            value(if diag_count == 0 {
                "No suggestions"
            } else {
                "…"
            })
            .into_any_element(),
        );
    }
    let speaking = matches!(
        shell.speech_state,
        everyword_core::SpeechState::Speaking { .. }
    );
    let listening = matches!(
        shell.speech_state,
        everyword_core::SpeechState::Listening { .. }
    );
    let speech_btns: Vec<AnyElement> = vec![
        Btn::new("read-aloud", Kind::Well)
            .label(if speaking {
                "Stop reading"
            } else {
                "Read aloud"
            })
            .on_click(on_shell(view, |this, _, cx| this.toggle_read_aloud(cx)))
            .into_any_element(),
        Btn::new("dictate", Kind::Well)
            .label(if listening {
                "Stop dictation"
            } else {
                "Dictate"
            })
            .on_click(on_shell(view, |this, window, cx| this.toggle_dictation(window, cx)))
            .into_any_element(),
    ];
    let pack_rows: Vec<AnyElement> = ModelPackId::ALL
        .iter()
        .zip(shell.model_packs.iter())
        .map(|(&id, state)| {
            let spec = model_pack_spec(id);
            let (label, disabled): (String, bool) = match state {
                ModelPackState::Ready => ("Installed".to_string(), true),
                ModelPackState::Downloading { pct } => (format!("Downloading {pct}%"), true),
                ModelPackState::Failed { .. } => ("Retry".to_string(), false),
                ModelPackState::NotInstalled => (format!("Download {} MB", spec.size_mb), false),
                ModelPackState::Unavailable { .. } => ("Unavailable".to_string(), true),
            };
            row(
                cx,
                spec.label,
                row_ctl(
                    Btn::new(
                        SharedString::from(format!("pack-{}", id.slug())),
                        Kind::Ghost,
                    )
                    .label(label)
                    .title(format!(
                        "{} pack: {} ({} MB)",
                        spec.label, spec.engine, spec.size_mb
                    ))
                    .disabled(disabled)
                    .on_click(on_shell(view, move |this, _, cx| {
                        this.install_model_pack(id, cx)
                    })),
                ),
            )
            .into_any_element()
        })
        .collect();
    sections(
        "more-tab",
        vec![
            disclosure(
                "writing",
                "Writing",
                false,
                Some(value(format!("{diag_count} suggestions")).into_any_element()),
                div()
                .flex()
                .flex_col()
                .gap(px(Grid::INSPECTOR_ROW_GAP))
                .child(row(cx, "Engine", row_ctl(engine)))
                .child(row(cx, "Suggestions", value(
                    match diag_count {
                        0 => "None".to_string(),
                        1 => "1 suggestion".to_string(),
                        n => format!("{n} suggestions"),
                    },
                )))
                .children(diag_rows)
                .child(
                    Btn::new("check-again", Kind::Well)
                        .label("Check again")
                        .wide()
                        .on_click(on_shell(view, |this, _, cx| {
                            this.refresh_diagnostics();
                            let n = this.diagnostics.len();
                            this.note(
                                match n {
                                    0 => "No suggestions — writing is clean".to_string(),
                                    1 => "1 suggestion".to_string(),
                                    n => format!("{n} suggestions"),
                                },
                                cx,
                            );
                        })),
                )
                .child(row(cx, "Speech", row_ctl(group(speech_btns))))
                .children(pack_rows)
                .child(
                    div()
                        .text_size(px(Grid::TEXT_SMALL))
                        .text_color(palette(cx).ink2_h())
                        .child("Local models install into the vault models folder; the system engine and built-in rules need none."),
                ),
                window,
                cx,
            )
            .into_any_element(),
            section(cx, "Flow")
                .child(row(cx, "Enter starts", row_ctl(select("next-style", &next, "Next paragraph style"))))
                .child(style_toggle("Keep with next", "Keep with next", style.keep_with_next, style.id.clone(), view, |d, on| {
                    d.keep_with_next = on
                }))
                .into_any_element(),
            numbering.into_any_element(),
            section(cx, "Style")
                .child(
                    Btn::new("style-new", Kind::Well)
                        .icon(IconGlyph::Plus)
                        .label("New style from this one")
                        .wide()
                        .on_click(on_shell(view, |this, window, cx| this.create_custom_style_from_selection(window, cx))),
                )
                .child(
                    Btn::new("style-redefine", Kind::Well)
                        .label("Redefine from selection")
                        .wide()
                        .on_click(on_shell(view, |this, window, cx| this.redefine_style_from_cursor(window, cx))),
                )
                .child(
                    Btn::new("style-delete", Kind::Ghost)
                        .label("Delete style")
                        .wide()
                        .disabled(style.built_in)
                        .on_click(on_shell(view, |this, window, cx| this.delete_selected_custom_style(window, cx))),
                )
                .into_any_element(),
            section(cx, "Style sets")
                .child(
                    Btn::new("style-set-save", Kind::Well)
                        .label("Save style set")
                        .wide()
                        .on_click(on_shell(view, |this, _, cx| this.save_style_set_to_vault(cx))),
                )
                .children(set_rows)
                .into_any_element(),
        ],
    )
}

/// The paper sizes the Document panel offers.
const PAPERS: [(PageSetup, &str); 2] = [(PageSetup::US_LETTER, "US Letter"), (PageSetup::A4, "A4")];

fn document_panel(view: Entity<EditorShell>, cx: &mut App) -> AnyElement {
    let shell = view.read(cx);
    let setup = shell.document.page_setup;
    // Orientation-neutral: a landscape A4 still matches the A4 segment.
    let (short_side, long_side) = (setup.width_pt.min(setup.height_pt), setup.width_pt.max(setup.height_pt));
    let paper = PAPERS
        .iter()
        .position(|(p, _)| (short_side - p.width_pt).abs() < 1.0 && (long_side - p.height_pt).abs() < 1.0);
    let (words, chars) = shell.document_counts;
    let pages = shell.doc_layout.page_count();
    let (top, bottom, sides) =
        (shell.margin_top_spin.clone(), shell.margin_bottom_spin.clone(), shell.margin_side_spin.clone());
    let set_paper = view.clone();
    let papers = Seg::new("paper-size", "Paper", PAPERS.map(|(_, label)| (label, None)), paper)
        .on_change(move |ix, window, cx| {
            set_paper.update(cx, |this, cx| {
                if let Some(&(setup, _)) = PAPERS.get(ix) {
                    // Changing paper keeps the orientation the document is in.
                    this.edit(EditGroup::Discrete, cx, |d| {
                        d.page_setup = setup.oriented(d.page_setup.is_landscape());
                    });
                    // The new paper brings its own margins; keep the margin fields in step.
                    this.sync_inspector_widgets(window, cx);
                }
            });
        })
        .build(true);
    let set_orientation = view.clone();
    let orientation = Seg::new(
        "page-orientation",
        "Orientation",
        [("Portrait", None), ("Landscape", None)],
        Some(if setup.is_landscape() { 1 } else { 0 }),
    )
    .on_change(move |ix, _, cx| {
        set_orientation.update(cx, |this, cx| {
            this.edit(EditGroup::Discrete, cx, |d| d.page_setup = d.page_setup.oriented(ix == 1));
        });
    })
    .build(true);
    let templates: Vec<AnyElement> = TemplateKind::ALL
        .into_iter()
        .map(|(kind, label)| {
            Btn::new(SharedString::from(format!("template-{label}")), Kind::Well)
                .label(label)
                .title(format!("Load {label} template"))
                .wide()
                .on_click(on_shell(&view, move |this, window, cx| this.load_template(kind, window, cx)))
                .into_any_element()
        })
        .collect();
    let vault_infos = shell
        .vault
        .as_ref()
        .and_then(|v| v.list_documents().ok())
        .unwrap_or_default();
    let vault_rows: Vec<AnyElement> = {
        let found = browser_filter(&vault_infos, &shell.vault_query, None, None);
        if found.is_empty() {
            vec![row(cx, "Documents", value("none found")).into_any_element()]
        } else {
            found
                .into_iter()
                .take(8)
                .map(|info| {
                    let doc_id = info.id.clone();
                    let whereabouts = match (info.folder.is_empty(), info.tags.is_empty()) {
                        (true, true) => String::new(),
                        (false, true) => format!(" · {}", info.folder),
                        (true, false) => format!(" · {}", info.tags.join(", ")),
                        (false, false) => format!(" · {} · {}", info.folder, info.tags.join(", ")),
                    };
                    let label = format!(
                        "{} — {} · {} words{whereabouts}",
                        info.title,
                        format_unix(info.modified_unix),
                        info.words
                    );
                    Btn::new(SharedString::from(format!("vault-open-{}", info.id)), Kind::Ghost)
                        .label(label)
                        .wide()
                        .on_click(on_shell(&view, move |this, _, cx| this.open_vault_document(&doc_id, cx)))
                        .into_any_element()
                })
                .collect()
        }
    };
    let snapshot_rows: Vec<AnyElement> = shell
        .vault
        .as_ref()
        .and_then(|v| v.list_snapshots(&shell.document.id).ok())
        .unwrap_or_default()
        .into_iter()
        .take(6)
        .map(|snapshot| {
            let snap_id = snapshot.id.clone();
            Btn::new(SharedString::from(format!("snapshot-{}", snapshot.id)), Kind::Ghost)
                .label(snapshot.name.clone())
                .wide()
                .title("Restore this snapshot (one undo step)")
                .on_click(on_shell(&view, move |this, window, cx| this.restore_snapshot(&snap_id, window, cx)))
                .into_any_element()
        })
        .collect();
    sections(
        "document",
        vec![
            section(cx, "Paper")
                .child(papers)
                .child(orientation)
                .into_any_element(),
            section(cx, "Margins")
                .child(row(cx, "Top", row_ctl(stepper("margin-top", &top, "Top margin"))))
                .child(row(cx, "Bottom", row_ctl(stepper("margin-bottom", &bottom, "Bottom margin"))))
                .child(row(cx, "Sides", row_ctl(stepper("margin-sides", &sides, "Side margins"))))
                .into_any_element(),
            section(cx, "Header and footer")
                .child(div().text_color(palette(cx).ink2_h()).child("Click a header or footer on the page to edit it. Fields:"))
                .children(BAND_FIELDS.iter().map(|(token, meaning)| row(cx, *meaning, value(*token))))
                .into_any_element(),
            section(cx, "Templates").children(templates).into_any_element(),
            section(cx, "Document")
                .child(row(cx, "Pages", value(pages.to_string())))
                .child(row(cx, "Words", value(words.to_string())))
                .child(row(cx, "Characters", value(chars.to_string())))
                .into_any_element(),
            section(cx, "Tags")
                .child(div().child(shell.tags_field.clone()))
                .into_any_element(),
            section(cx, "Vault")
                .child(div().child(shell.folder_field.clone()))
                .child(div().child(shell.vault_query_field.clone()))
                .children(vault_rows)
                .into_any_element(),
            section(cx, "Version history")
                .child(
                    Btn::new("snapshot-save", Kind::Well)
                        .label("Save snapshot")
                        .wide()
                        .on_click(on_shell(&view, |this, _, cx| this.save_snapshot_now(cx))),
                )
                .children(snapshot_rows)
                .into_any_element(),
        ],
    )
}

/// `.tile-paper`'s height: a tile's paper is `0.56` as tall as it is wide.
const TILE_PAPER_H: f32 =
    ((Grid::STAGING_W - Grid::INSPECTOR_PAD * 2. - Grid::INSPECTOR_ROW_GAP * 2.) / 3. - Grid::U * 3.) * 0.56;

const STAGE_ALIGNS: [(TextAlign, IconGlyph, &str); 3] = [
    (TextAlign::Left, IconGlyph::AlignLeft, "Align figure left"),
    (TextAlign::Center, IconGlyph::AlignCenter, "Center figure"),
    (TextAlign::Right, IconGlyph::AlignRight, "Align figure right"),
];

/// `Staging`: the figure sheet. A figure never lands unchecked: the sheet says whether it fits the
/// space left on the page before it is placed, and places it on the next page, loudly, when it does not.
pub fn render_image_staging_panel(
    staging: &ImageStagingState,
    page: usize,
    empty_page: SpaceBudget,
    anchors: Rc<Anchors>,
    view: Entity<EditorShell>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let ImageStagingState::Staging { visual, width_pt, height_pt, align, budget, ref fit, crop, .. } = *staging else {
        return div().into_any_element();
    };
    // Short windows (landscape phones) get the compact sheet: flatter tiles, tighter gaps, no
    // Width row — sized to fit under the bar without scrolling at ordinary phone heights.
    let viewport_h = view.read(cx).viewport_h;
    let short = viewport_h > 0. && viewport_h < 560.;
    let tiles = FIGURE_KINDS.map(|(kind, label)| {
        let on = kind == visual;
        let anchors = anchors.clone();
        let paper = canvas(
            move |b, _, _| {
                if on {
                    anchors.staged_tile.set(b);
                }
            },
            move |b, _, window, _| crate::editor::paint_vector_figure(b, kind, window),
        )
        .w_full()
        .h(px(if short { 24. } else { TILE_PAPER_H }));
        Tile::new(
            SharedString::from(format!("stage-kind-{label}")),
            label,
            on,
            paper,
            on_shell(&view, move |this, window, cx| this.stage_figure(kind, window, cx)),
        )
        .into_any_element()
    });
    let fits_a_page = height_pt <= empty_page.remaining_height_pt && width_pt <= empty_page.available_width_pt;
    let status = match *fit {
        FitOutcome::Fits { .. } => fit_status(cx, 
            true,
            format!("Fits on page {}, {} pt to spare", page + 1, (budget.remaining_height_pt - height_pt).floor()),
            None,
        ),
        FitOutcome::NotEnoughSpace { overflow_width_pt, overflow_height_pt, suggested_width_pt, .. } => fit_status(cx, 
            false,
            // The design only meets a figure too tall; one wider than the column says so the same way.
            if overflow_width_pt > 0.0 {
                format!("{} pt too wide for the page", overflow_width_pt.ceil())
            } else {
                format!("{} pt too tall for page {}", overflow_height_pt.ceil(), page + 1)
            },
            (suggested_width_pt >= FIGURE_MIN_W).then(|| {
                Btn::new("stage-fit-to-space", Kind::Well)
                    .label("Fit to space")
                    .on_click(on_shell(&view, |this, window, cx| {
                        this.dispatch_image_staging(ImageStagingEvent::ShrinkToFit, window, cx)
                    }))
                    .into_any_element()
            }),
        ),
    };
    let fits = matches!(fit, FitOutcome::Fits { .. });
    // The sheet is `STAGING_W` wide on a desktop; on a phone it is the free desk (between the
    // docked panels) minus its gaps, so it never slides under the inspector's glass.
    let shell = view.read(cx);
    let free_w = shell.free_desk_w(shell.viewport_w);
    let sheet_w = if free_w > 0. { Grid::STAGING_W.min((free_w - Grid::FLOAT_GAP * 2.).max(Grid::U * 20.)) } else { Grid::STAGING_W };
    let set_align = view.clone();
    let aligns = Seg::new(
        "stage-align",
        "Figure alignment",
        STAGE_ALIGNS.map(|(_, icon, title)| (title, Some(icon))),
        STAGE_ALIGNS.iter().position(|(a, ..)| *a == align),
    )
    .hide_text(true)
    .on_change(move |ix, window, cx| {
        if let Some(&(a, ..)) = STAGE_ALIGNS.get(ix) {
            set_align.update(cx, |this, cx| this.dispatch_image_staging(ImageStagingEvent::SetAlign(a), window, cx));
        }
    })
    .build(false);
    let resize = view.clone();
    // A short window (landscape phone) caps the sheet below the bar and scrolls it, instead of
    // clipping Cancel/Place past the window's bottom edge onto the HUD. On short windows the
    // HUD's strip at the bottom is reserved too, so the sheet never paints over the pill.
    let hud_reserve = if short { Grid::HUD_HEIGHT + Grid::U * 5. } else { 0. };
    let sheet_max_h = viewport_h - 40. - Grid::BAR_HEIGHT - Grid::FLOAT_GAP * 2. - hud_reserve;
    float_glass(div(), cx, Grid::FLOAT_RADIUS)
        .block_mouse_except_scroll()
        .id("figure-sheet")
        .aria_label("Figure")
        .w(px(sheet_w))
        .when(viewport_h > 0., |d| d.max_h(px(sheet_max_h.max(160.))))
        .on_mouse_down(parallax::gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            ScrollView::new("figure-sheet-scroll")
                .size_full()
                .track_scroll(&anchors.figure_scroll)
                .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
                .accessibility_label("Figure options")
                .child(
            div()
                .flex()
                .flex_col()
                .gap(px(if short { Grid::U } else { Grid::INSPECTOR_ROW_GAP }))
                .p(px(Grid::INSPECTOR_PAD))
                .child(
                    div()
                        .id("figure-kinds")
                        .role(Role::RadioGroup)
                        .aria_label("Figure kind")
                        .flex()
                        .gap(px(Grid::INSPECTOR_ROW_GAP))
                        .children(tiles),
                )
                .when(!short, |d| d.child(row(cx, "Width", value(format!("{} × {} pt", width_pt.round(), height_pt.round())))))
                .child(Slider::new(
                    "stage-width",
                    "Figure width",
                    width_pt,
                    (FIGURE_MIN_W, budget.available_width_pt.floor()),
                    move |w, window, cx| {
                        resize.update(cx, |this, cx| this.dispatch_image_staging(ImageStagingEvent::SetWidth(w), window, cx));
                    },
                ))
                .child(row(cx, "Align", aligns))
                .child(disclosure(
                    "stage-crop",
                    "Crop",
                    false,
                    None,
                    {
                        let mut controls: Vec<AnyElement> = Vec::new();
                        for (id, label, value) in [
                            ("left", "Crop left", crop.left),
                            ("top", "Crop top", crop.top),
                            ("width", "Crop width", crop.width),
                            ("height", "Crop height", crop.height),
                        ] {
                            let crop_view = view.clone();
                            let base = crop.clamped();
                            controls.push(
                                Slider::new(
                                    SharedString::from(format!("stage-crop-{id}")),
                                    SharedString::from(format!("{label} percent")),
                                    value * 100.0,
                                    (2.0, 100.0),
                                    move |v, window, cx| {
                                        let mut c = base;
                                        match id {
                                            "left" => c.left = v / 100.0,
                                            "top" => c.top = v / 100.0,
                                            "width" => c.width = v / 100.0,
                                            _ => c.height = v / 100.0,
                                        }
                                        crop_view.update(cx, |this, cx| {
                                            this.dispatch_image_staging(ImageStagingEvent::SetCrop(c), window, cx)
                                        });
                                    },
                                )
                                .into_any_element(),
                            );
                        }
                        div().flex().flex_col().gap(px(Grid::INSPECTOR_ROW_GAP)).children(controls)
                    },
                    window,
                    cx,
                ))
                .child(status.id("figure-fit").role(Role::Status))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(Grid::INSPECTOR_ROW_GAP))
                        .child(Btn::new("stage-cancel", Kind::Ghost).label("Cancel").on_click(on_shell(&view, |this, window, cx| {
                            this.dispatch_image_staging(ImageStagingEvent::Cancel, window, cx)
                        })))
                        .child(
                            Btn::new("stage-place", Kind::Primary)
                                .label(if fits { "Place".to_string() } else { format!("Place on page {}", page + 2) })
                                .title("Place figure on the page")
                                .disabled(!fits && !fits_a_page)
                                .on_click(on_shell(&view, |this, window, cx| this.commit_staged_image_with_flight(window, cx))),
                        ),
                ),
                ),
        )
        .into_any_element()
}
