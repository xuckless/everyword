#![allow(clippy::expect_used)]

//! Headless real-shaper visual layout & accessibility verification suite.
//!
//! Uses `HeadlessAppContext` backed by the host OS's real `PlatformTextSystem` (zero display
//! server required) plus `VisualTestContext` accessibility inspection to verify:
//! - Multi-page physical sheet geometry (`Page 1`, `Page 2`, ...), symmetric centering, and zoom scaling
//! - 3-column Header & Footer cells strictly inside page top/bottom margins on every page
//! - Every visual text row, table cell, code line, and figure strictly bounded inside `body_bounds`
//! - Accessibility roles and labels for the unified Pages toolbar and `Style | Layout | More` inspector

use everyword_app::editor::VisualRowKind;
use everyword_app::theme::{Grid, RegisteredShaders};
use everyword_app::{EditorShell, launch, showcase_document};
use everyword_core::{DocPos, Document, ImageVisualKind, StyleSet, TemplateKind, TextAlign};
use parallax::gpui::{
    AppContext as _, HeadlessAppContext, TestAppContext, accesskit::Role, point, px, size,
};
use parallax::widgets::Root;

#[test]
fn headless_real_font_shaper_paginates_multi_page_document_without_margin_overflow() {
    let platform =
        parallax::platform::current_platform(true).expect("headless platform available");
    let mut hcx = HeadlessAppContext::new(platform.text_system());

    // Build a multi-section document with headings, tables, figures, lists, and code blocks
    let mut doc = showcase_document();
    for section in 2..=6 {
        let _ = doc.push_paragraph("heading-1", format!("Section {section} — Timing Analysis"));
        for p in 1..=4 {
            let _ = doc.push_paragraph(
                "body",
                format!(
                    "Paragraph {section}.{p}: Real font shaping measures glyph advances and wraps lines cleanly at page margins, flowing excess lines onto subsequent pages with zero overlap."
                ),
            );
        }
    }

    hcx.update(|cx| {
        launch(cx);
        cx.set_reduce_motion(true);
    });

    let mut shell_slot = None;
    let win = hcx
        .open_window(size(px(1280.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| EditorShell::with_vault(doc, None, window, cx));
            shell_slot = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .expect("headless window opened");

    hcx.run_until_parked();
    let _ = hcx.update_window(win.into(), |_, window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    hcx.run_until_parked();

    let shell = shell_slot.expect("shell entity");
    hcx.read_entity(&shell, |s, _| {
        let layout = s.doc_layout();
        assert!(
            layout.pages.len() >= 2,
            "Multi-section document must paginate into >= 2 sheets, got {}",
            layout.pages.len()
        );

        // Verify strictly increasing non-overlapping page sheets and 3-col headers/footers on every page
        for (i, page) in layout.pages.iter().enumerate() {
            assert!(page.sheet_bounds.size.width > px(500.));
            assert!(page.sheet_bounds.size.height > px(700.));
            if i > 0 {
                let prev = &layout.pages[i - 1];
                let prev_bottom = prev.sheet_bounds.origin.y + prev.sheet_bounds.size.height;
                assert!(
                    page.sheet_bounds.origin.y >= prev_bottom + px(20.),
                    "Page {} must sit below Page {} with visible dark workspace gap",
                    i + 1,
                    i
                );
            }

            // 3 header cellssit above `body_bounds`, 3 footer cells sit below `body_bounds`
            for col in 0..3 {
                let hc = page.header_cells[col];
                let fc = page.footer_cells[col];
                assert!(
                    hc.origin.y + hc.size.height <= page.body_bounds.origin.y + px(1.),
                    "Header col {col} on page {i} must stay in top margin"
                );
                assert!(
                    fc.origin.y >= page.body_bounds.origin.y + page.body_bounds.size.height - px(1.),
                    "Footer col {col} on page {i} must stay in bottom margin"
                );
                if col > 0 {
                    let prev_hc = page.header_cells[col - 1];
                    assert!(
                        hc.origin.x >= prev_hc.origin.x + prev_hc.size.width,
                        "Header columns must not overlap horizontally"
                    );
                }
            }
        }

        // Verify EVERY visual row across the entire document stays strictly inside its page's body_bounds!
        assert!(!layout.rows.is_empty());
        for (r_idx, row) in layout.rows.iter().enumerate() {
            let page = &layout.pages[row.page_idx];
            let body_top = page.body_bounds.origin.y - px(1.);
            let body_bot = page.body_bounds.origin.y + page.body_bounds.size.height + px(2.);
            assert!(
                row.row_bounds.origin.y >= body_top,
                "Row {r_idx} overflowed top body margin on page {}",
                row.page_idx
            );
            assert!(
                row.row_bounds.origin.y + row.row_bounds.size.height <= body_bot,
                "Row {r_idx} overflowed bottom body margin into footer on page {}",
                row.page_idx
            );
        }
    });
}

/// Pasted/hand-edited extremes — a figure larger than the page, an unbreakable 400-char
/// token, a 500-char code line, a wide table — must stay inside the sheet's body box at
/// desktop, laptop and phone widths alike. Nothing may escape the white workspace.
#[test]
fn oversized_figures_and_unbroken_tokens_stay_on_the_sheet() {
    let platform = parallax::platform::current_platform(true).expect("headless platform available");
    for width in [1280f32, 900., 390.] {
        let mut hcx = HeadlessAppContext::new(platform.text_system());
        hcx.update(|cx| {
            launch(cx);
            cx.set_reduce_motion(true);
        });

        let mut doc = Document::new("wild", "Wild Paste", StyleSet::default_presets());
        let _ = doc.push_paragraph("body", &"x".repeat(400));
        doc.insert_image_after(
            0,
            everyword_core::ImageBlock {
                asset_id: "huge".into(),
                alt_text: "a caption far longer than the figure is wide, going on and on and on and on".into(),
                intrinsic: everyword_core::ImageDimensions { width_px: 5000, height_px: 4000 },
                display_width_pt: 5000.0,
                display_height_pt: 4000.0,
                visual: ImageVisualKind::External,
                align: TextAlign::Center,
                crop: Default::default(),
                page_break_before: false,
                asset_bytes: Vec::new(),
                asset_format: "png".into(),
            },
        );
        let _ = doc.push_code_block("rust", &format!("let s = \"{}\";", "y".repeat(500)), true);
        doc.insert_table_after(2, 2, 8, true);

        let mut shell_slot = None;
        let win = hcx
            .open_window(size(px(width), px(800.)), |window, cx| {
                let shell = cx.new(|cx| EditorShell::with_vault(doc, None, window, cx));
                shell_slot = Some(shell.clone());
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .expect("headless window opened");
        hcx.run_until_parked();
        let _ = hcx.update_window(win.into(), |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        });
        hcx.run_until_parked();

        let shell = shell_slot.expect("shell entity");
        hcx.read_entity(&shell, |s, _| {
            let layout = s.doc_layout();
            assert!(!layout.pages.is_empty(), "{width}px: pages laid out");
            for (r_idx, row) in layout.rows.iter().enumerate() {
                let body = layout.pages[row.page_idx].body_bounds;
                let right = row.row_bounds.origin.x + row.row_bounds.size.width;
                let bottom = row.row_bounds.origin.y + row.row_bounds.size.height;
                assert!(
                    row.row_bounds.origin.x >= body.origin.x - px(1.)
                        && right <= body.origin.x + body.size.width + px(1.),
                    "{width}px row {r_idx} escaped the body box horizontally: {:?}",
                    row.row_bounds
                );
                assert!(
                    row.row_bounds.origin.y >= body.origin.y - px(1.)
                        && bottom <= body.origin.y + body.size.height + px(2.),
                    "{width}px row {r_idx} escaped the body box vertically: {:?} body {:?}",
                    row.row_bounds,
                    body
                );
                if let VisualRowKind::Image { image_bounds, .. } = &row.kind {
                    let i_right = image_bounds.origin.x + image_bounds.size.width;
                    let i_bottom = image_bounds.origin.y + image_bounds.size.height;
                    assert!(
                        image_bounds.origin.x >= body.origin.x - px(1.)
                            && i_right <= body.origin.x + body.size.width + px(1.)
                            && image_bounds.origin.y >= body.origin.y - px(1.)
                            && i_bottom <= body.origin.y + body.size.height + px(1.),
                        "{width}px oversized figure escaped the sheet: {:?} body {:?}",
                        image_bounds,
                        body
                    );
                }
            }
        });
    }
}

/// The document's pagination is a function of the document and the zoom scale only:
/// the same structure (pages, rows, per-row document ranges) must come out at desktop,
/// phone and 100x100 windows, and at 100%/50%/25% scales. Window aspect never rewraps.
#[test]
fn pagination_is_window_and_scale_invariant() {
    use everyword_app::editor::{FontCatalog, build_document_layout};
    use parallax::gpui::Bounds;

    let platform = parallax::platform::current_platform(true).expect("headless platform available");
    let mut hcx = HeadlessAppContext::new(platform.text_system());
    hcx.update(|cx| {
        launch(cx);
        cx.set_reduce_motion(true);
    });

    let mut doc = Document::new("inv", "Invariant", StyleSet::default_presets());
    let _ = doc.push_paragraph("title", "Invariant Layout");
    doc.insert_toc_after(0, Default::default());
    for section in 1..=3 {
        let _ = doc.push_paragraph("heading-1", format!("Section {section}"));
        for p in 1..=3 {
            let _ = doc.push_paragraph(
                "body",
                format!(
                    "Paragraph {section}.{p} with enough words to wrap across several lines at any reasonable page width, checking that wrapping is a function of the page, not the window."
                ),
            );
        }
        let _ = doc.push_code_block("rust", "fn invariant() -> bool { true }", true);
    }
    doc.insert_table_after(doc.blocks.len() - 1, 8, 3, true);
    let _ = doc.push_paragraph("heading-1", "After the table");
    let _ = doc.push_paragraph("body", "Trailing paragraph after the table: its page proves table row heights scale with zoom.");

    let structure = |hcx: &mut HeadlessAppContext, win: parallax::gpui::WindowHandle<parallax::widgets::Root>, scale: f32, w: f32, h: f32| {
        let doc = doc.clone();
        hcx.update_window(win.into(), |_, window, cx| {
            let fonts = FontCatalog::resolve(cx);
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(w), px(h)));
            let layout = build_document_layout(&doc, &fonts, scale, (px(0.), px(0.)), bounds, window);
            let rows: Vec<(usize, usize, usize, usize, usize)> = layout
                .rows
                .iter()
                .map(|r| (r.block_idx, r.page_idx, r.doc_start.cell_idx, r.doc_start.offset, r.doc_end.offset))
                .collect();
            (layout.pages.len(), rows)
        })
        .expect("layout built")
    };

    let mut shell_slot = None;
    let seed = doc.clone();
    let win = hcx
        .open_window(size(px(1280.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| EditorShell::with_vault(seed, None, window, cx));
            shell_slot = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .expect("headless window opened");
    let _ = shell_slot;

    // Same zoom, wildly different windows (down to 100x100): identical structure.
    let baseline = structure(&mut hcx, win, 1.0, 1600., 900.);
    assert!(baseline.0 >= 2, "fixture paginates, got {} page(s)", baseline.0);
    for (w, h) in [(390f32, 700f32), (100., 100.), (320., 200.)] {
        let got = structure(&mut hcx, win.clone(), 1.0, w, h);
        assert_eq!(got, baseline, "layout at {w}x{h} must match the desktop layout at 100%");
    }
    // Same window, different zooms: structure tracks the scale, never the window.
    for scale in [0.5f32, 0.25, 0.13] {
        let got = structure(&mut hcx, win.clone(), scale, 390., 700.);
        assert_eq!(got, baseline, "layout at {scale} scale must match the 100% structure");
    }
}

#[parallax::gpui::test]
fn accessibility_tree_exposes_pages_toolbar_and_inspector_controls(cx: &mut TestAppContext) {
    cx.update(|cx| {
        launch(cx);
        cx.set_reduce_motion(true);
    });
    let mut shell_slot = None;
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let doc = Document::from_template(TemplateKind::Essay);
        let shell = cx.new(|cx| EditorShell::with_vault(doc, None, window, cx));
        shell_slot = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_slot.expect("editor opened");
    vcx.simulate_resize(size(px(1280.), px(900.)));
    vcx.simulate_accessibility_activation();
    vcx.update(|window, cx| window.draw(cx).clear(cx));

    let updates = vcx.a11y_tree_updates();
    assert!(!updates.is_empty(), "accessibility tree emitted updates");

    let all_labels: Vec<String> = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .filter_map(|(_, n)| n.label().map(str::to_string))
        .collect();

    for expected in [
        "Close window",
        "Stage a figure",
        "Paragraph style",
        "Inspector",
        "Font size in points",
        "Paragraph alignment",
        "Text colour",
    ] {
        assert!(
            all_labels.iter().any(|l| l.contains(expected)),
            "Expected accessible control '{expected}' in tree; found labels: {all_labels:?}"
        );
    }

    let has_spinbutton = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .any(|(_, n)| n.role() == Role::SpinButton);
    assert!(has_spinbutton, "Expected Parallax SpinButton nodes in accessibility tree");

    // Generic (elastic) toggles are named by their visible labels: each is a node of its role.
    let named = |vcx: &mut parallax::gpui::VisualTestContext, role: Role, label: &str| {
        vcx.a11y_tree_updates()
            .iter()
            .flat_map(|u| u.nodes.iter())
            .any(|(_, n)| n.role() == role && n.label().is_some_and(|l| l.contains(label)))
    };
    for (tab, labels) in [
        (everyword_app::FormatTab::Layout, &["Accent bar", "Tinted surface", "Outline", "Drop cap"][..]),
        (everyword_app::FormatTab::More, &["Keep with next", "Number each"][..]),
    ] {
        vcx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.format_tab = tab;
                cx.notify();
            })
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        for label in labels {
            assert!(named(vcx, Role::Switch, label), "'{label}' is a named switch on the {tab:?} tab");
        }
    }
}

#[test]
fn glass_shader_compiles_and_fit_keeps_the_page_clear_of_the_docked_glass() {
    let platform =
        parallax::platform::current_platform(true).expect("headless platform available");
    let mut hcx = HeadlessAppContext::new(platform.text_system());

    let mut doc = Document::new("just-doc", "Editorial Justification", StyleSet::default_presets());
    let para = " Editorial typography distributes inter-word whitespace evenly across every soft-wrapped line so both left and right column edges form crisp architectural verticals, while the final line of each paragraph rests naturally without awkward stretching.";
    let _ = doc.push_paragraph("body", para.trim());

    hcx.update(|cx| {
        launch(cx);
        cx.set_reduce_motion(true);
        let shaders = cx
            .try_global::<RegisteredShaders>()
            .copied()
            .unwrap_or_default();
        assert!(shaders.glass.is_some(), "GLASS_WGSL must pass Naga WGSL/MSL/HLSL validation");
    });

    let mut shell_slot = None;
    let win = hcx
        .open_window(size(px(1280.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| EditorShell::with_vault(doc, None, window, cx));
            shell_slot = Some(shell.clone());
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .expect("headless window opened");

    hcx.run_until_parked();
    let _ = hcx.update_window(win.into(), |_, window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    hcx.run_until_parked();

    let shell = shell_slot.expect("shell entity");
    hcx.read_entity(&shell, |s, _| {
        // Default Body style uses true Justify; UI font choices contain zero Monospace / parenthetical tags.
        assert_eq!(s.document().effective_align(0), TextAlign::Justify);

        let layout = s.doc_layout();
        let page0 = &layout.pages[0];
        // Page 1 starts a top pad under the docked bar, and Fit keeps it a gutter from the docked
        // navigator and inspector.
        assert!(
            page0.sheet_bounds.origin.y.as_f32() >= Grid::CANVAS_TOP_PAD,
            "Page 1 top ({}) must clear the docked bar",
            page0.sheet_bounds.origin.y.as_f32()
        );
        let sheet_left = page0.sheet_bounds.origin.x.as_f32();
        let sheet_right = sheet_left + page0.sheet_bounds.size.width.as_f32();
        assert!(
            sheet_left >= Grid::NAV_W + Grid::PAGE_GUTTER - 1.0,
            "Page 1 left edge ({sheet_left}) must clear the docked navigator"
        );
        assert!(
            sheet_right <= 1280.0 - Grid::INSPECTOR_DEFAULT_W - Grid::PAGE_GUTTER + 1.0,
            "Page 1 right edge ({sheet_right}) must clear the docked inspector"
        );

        // Verify soft-wrapped Body rows have exact right-margin flush justification (`<= 1.2px` tolerance)
        // while the final non-wrapped paragraph row stays naturally spaced (`justified: None`).
        assert!(layout.rows.len() >= 2, "Body paragraph must wrap into >= 2 rows");
        let mut saw_justified_wrap = false;
        for (idx, row) in layout.rows.iter().enumerate() {
            if let VisualRowKind::Text {
                text_origin,
                text_width,
                justified,
                text_start,
                text_len,
                ..
            } = &row.kind
            {
                if row.is_soft_wrapped {
                    let j = justified
                        .as_ref()
                        .expect("soft-wrapped Justify row must carry JustifiedRow");
                    let last_w = j.words.last().expect("non-empty justified words");
                    let right_edge = (last_w.x_offset + last_w.shaped.width).as_f32();
                    let target_w = text_width.as_f32();
                    assert!(
                        (right_edge - target_w).abs() <= 1.5,
                        "Row {idx} justified right edge ({right_edge:.2}) must meet text_width ({target_w:.2})"
                    );
                    saw_justified_wrap = true;

                    // Round-trip caret X <-> hit-test across stretched inter-word spaces!
                    let mid_pos = DocPos::at(row.block_idx, text_start + text_len / 2);
                    let (_, caret_pt, _) = layout.locate_caret(mid_pos);
                    let hit = layout.pos_for_point(point(caret_pt.x, text_origin.y + px(4.)));
                    assert_eq!(
                        hit, mid_pos,
                        "Justified row caret X must round-trip cleanly through pos_for_point"
                    );
                } else {
                    assert!(
                        justified.is_none(),
                        "Final non-wrapped paragraph line must not stretch inter-word spaces"
                    );
                }
            }
        }
        assert!(saw_justified_wrap);
    });
}

/// Bold must look bold: in every catalog family, and in the variable fonts (one file for every
/// weight, such as Noto Sans and Adwaita Sans) that Linux desktops ship, bold text shapes wider
/// than regular text. Families not installed on this machine are skipped.
#[test]
fn bold_text_renders_bold_in_catalog_and_variable_fonts() {
    use everyword_app::editor::FontCatalog;
    use parallax::gpui::{Empty, Font, FontWeight, SharedString, TextRun};
    let platform =
        parallax::platform::current_platform(true).expect("headless platform available");
    let mut hcx = HeadlessAppContext::new(platform.text_system());
    let win = hcx
        .open_window(size(px(800.), px(600.)), |_, cx| cx.new(|_| Empty))
        .expect("headless window opened");
    let _ = hcx.update_window(win.into(), |_, window, cx| {
        let fonts = FontCatalog::resolve(cx);
        let installed = cx.text_system().all_font_names();
        let variable = ["Noto Sans", "Noto Serif", "Adwaita Sans"]
            .into_iter()
            .filter(|name| installed.iter().any(|f| f == name))
            .map(SharedString::from);
        let text = "Heavy weights widen every glyph";
        let width = |family: &SharedString, weight: FontWeight| {
            let font = Font { family: family.clone(), weight, ..Default::default() };
            let run = TextRun { len: text.len(), font, color: Default::default(), background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_line(text.into(), px(16.), &[run], None).width
        };
        for family in [fonts.serif.clone(), fonts.sans.clone(), fonts.mono.clone()].into_iter().chain(variable) {
            let (regular, bold) = (width(&family, FontWeight::NORMAL), width(&family, FontWeight::BOLD));
            // Monospace bold keeps the advance; it must still be a distinct face.
            let distinct = cx.text_system().resolve_font(&Font { family: family.clone(), ..Default::default() })
                != cx.text_system().resolve_font(&Font { family: family.clone(), weight: FontWeight::BOLD, ..Default::default() });
            assert!(bold > regular || (family == fonts.mono && distinct), "{family}: bold ({bold:?}) is no wider than regular ({regular:?})");
        }
    });
}

/// Pagination rules hold wherever the page break lands: sweeping the amount of filler before a
/// heading and a five-line paragraph moves the break across every line of both, and on every
/// layout no page holds a single line of a multi-line paragraph (no widows or orphans) and the
/// heading always shares a page with the first line of the paragraph after it.
#[test]
fn pagination_keeps_headings_with_next_and_prevents_widows_and_orphans() {
    use everyword_app::editor::{FontCatalog, build_document_layout};
    use parallax::gpui::{Bounds, Empty};
    let platform =
        parallax::platform::current_platform(true).expect("headless platform available");
    let mut hcx = HeadlessAppContext::new(platform.text_system());
    let win = hcx
        .open_window(size(px(1280.), px(900.)), |_, cx| cx.new(|_| Empty))
        .expect("headless window opened");
    let long = "Pagination must never strand a single line of this paragraph at the foot or the head of a page, so it is long enough to wrap onto five lines of the page body at the default size. ".repeat(2);
    let mut checked_breaks = 0;
    for filler in 0..60 {
        let mut doc = Document::new("p", "Pagination", StyleSet::default_presets());
        for i in 0..filler {
            let _ = doc.push_paragraph("body", format!("Filler line {i}."));
        }
        let heading = doc.blocks.len();
        let _ = doc.push_paragraph("heading-1", "Section heading");
        let _ = doc.push_paragraph("body", long.trim_end());
        let _ = doc.push_paragraph("body", long.trim_end());

        let _ = hcx.update_window(win.into(), |_, window, cx| {
            let fonts = FontCatalog::resolve(cx);
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(900.)));
            let layout = build_document_layout(&doc, &fonts, 1.0, (px(0.), px(0.)), bounds, window);
            let rows_of = |block: usize| layout.rows.iter().filter(move |r| r.block_idx == block);
            for block in heading + 1..doc.blocks.len() {
                let pages: Vec<usize> = rows_of(block).map(|r| r.page_idx).collect();
                assert!(pages.len() >= 3, "test paragraph must wrap to several lines");
                let mut runs = pages.chunk_by(|a, b| a == b);
                if pages.first() != pages.last() {
                    checked_breaks += 1;
                    assert!(runs.all(|run| run.len() >= 2), "filler {filler}: block {block} left a widow or orphan: {pages:?}");
                }
            }
            let heading_page = rows_of(heading).next_back().map(|r| r.page_idx);
            let next_page = rows_of(heading + 1).next().map(|r| r.page_idx);
            assert_eq!(heading_page, next_page, "filler {filler}: heading separated from its paragraph");
        });
    }
    assert!(checked_breaks >= 4, "the sweep must break inside the paragraphs ({checked_breaks})");
}

/// A long table cell wraps inside its column: its row grows to fit every line, the other cells
/// of the row keep the same height, and the caret walks the cell's lines with Up/Down and
/// Home/End before leaving the row.
#[test]
fn table_cells_wrap_and_the_caret_walks_their_lines() {
    use everyword_app::editor::{FontCatalog, build_document_layout};
    use everyword_core::{BlockKind, TableBlock};
    use parallax::gpui::{Bounds, Empty};
    let platform =
        parallax::platform::current_platform(true).expect("headless platform available");
    let mut hcx = HeadlessAppContext::new(platform.text_system());
    let win = hcx
        .open_window(size(px(1280.), px(900.)), |_, cx| cx.new(|_| Empty))
        .expect("headless window opened");
    let mut doc = Document::new("t", "Tables", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "Above the table.");
    let mut table = TableBlock::new(3, 3, true);
    let long = "This cell holds a sentence long enough to wrap onto several lines inside its column.";
    table.cells[1][1] = long.to_owned();
    table.cells[2][1] = "short".to_owned();
    let style = doc.blocks[0].style.clone();
    let _ = doc.insert_block_after(0, style, BlockKind::Table(table));
    let (tb, long_cell, below_cell) = (1, 4, 7);

    let _ = hcx.update_window(win.into(), |_, window, cx| {
        let fonts = FontCatalog::resolve(cx);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(900.)));
        let layout = build_document_layout(&doc, &fonts, 1.0, (px(0.), px(0.)), bounds, window);
        let rows: Vec<_> = layout.rows.iter().filter(|r| r.block_idx == tb).collect();
        assert_eq!(rows.len(), 3, "one visual row per table row");
        let cols = match &rows[1].kind {
            VisualRowKind::TableRow { cols, .. } => cols,
            _ => unreachable!("table rows lay out as TableRow"),
        };
        let cell = &cols[1];
        assert!(cell.lines.len() >= 3, "the long cell wraps ({} lines)", cell.lines.len());
        assert!(rows[1].row_bounds.size.height > rows[2].row_bounds.size.height * 2.0, "the row grows with its tallest cell");
        assert!(cols.iter().all(|c| c.cell_bounds.size.height == rows[1].row_bounds.size.height), "every cell in a row shares its height");
        let text: String = cell.lines.iter().map(|l| l.shaped.text.to_string()).collect();
        assert_eq!(text, long, "wrapped lines cover the cell text exactly once");
        for pair in cell.lines.windows(2) {
            assert!(pair[1].origin.y > pair[0].origin.y, "lines stack downward");
        }

        let start = DocPos::cell(tb, long_cell, 0);
        let (down, _) = layout.move_vertical(start, 1, None);
        assert_eq!((down.block_idx, down.cell_idx), (tb, long_cell), "Down stays in the wrapped cell");
        assert_eq!(cell.line_of(down.offset), 1, "Down reaches the cell's second line");
        let (line_start, line_end) = layout.visual_line_endpoints(down);
        assert_eq!(line_start.offset, cell.lines[1].start, "Home goes to the start of the visual line");
        assert!(line_end.offset < cell.lines[2].start, "End stays on the visual line");
        assert_eq!(layout.locate_caret(line_end).1.y, cell.lines[1].origin.y, "the line end draws on that line");

        let last = DocPos::cell(tb, long_cell, long.len());
        let (out, _) = layout.move_vertical(last, 1, None);
        assert_eq!(out.cell_idx, below_cell, "Down from the last line leaves for the next row");
        let (back, _) = layout.move_vertical(DocPos::cell(tb, below_cell, 0), -1, None);
        assert_eq!(back.cell_idx, long_cell, "Up enters the wrapped cell");
        assert_eq!(cell.line_of(back.offset), cell.lines.len() - 1, "Up enters on the cell's last line");
        let (up, _) = layout.move_vertical(start, -1, None);
        assert_eq!(up.cell_idx, 1, "Up from the first line reaches the header row");
    });
}

/// One state of the editor to lay out: what the window shows besides the showcase document with the
/// caret in its first question.
type Scene = (&'static str, fn(&mut EditorShell, &mut parallax::gpui::Window, &mut parallax::gpui::Context<EditorShell>));

const SCENES: [Scene; 6] = [
    ("format style", |s, _, _| s.format_tab = everyword_app::FormatTab::Style),
    ("format layout", |s, _, _| s.format_tab = everyword_app::FormatTab::Layout),
    ("format more", |s, _, _| s.format_tab = everyword_app::FormatTab::More),
    ("document", |s, _, _| s.inspector = everyword_app::Dock::Open(everyword_app::InspectorMode::Document)),
    ("figure sheet", |s, w, cx| s.open_image_staging_for_test(ImageVisualKind::CircuitSchematic, w, cx)),
    // A find selects its match, which raises the selection bar under the open find bar.
    ("find with a match", |_, _, _| {}),
];

/// The docked and floating chrome never lets two controls cover parts of each other (a hit box that
/// spills into its neighbour, glass over glass) or run out of the window, whatever the panel, the
/// floating sheet and the window's width. The inspector's resize seam straddles the inspector's edge
/// by design, so it is the one control left out.
#[parallax::gpui::test]
fn controls_never_overlap_or_leave_the_window(cx: &mut TestAppContext) {
    use parallax::gpui::accesskit::Rect;
    cx.update(|cx| {
        launch(cx);
        cx.set_reduce_motion(true);
    });
    let partly = |a: &Rect, b: &Rect| {
        let meet = a.x0 < b.x1 - 0.5 && b.x0 < a.x1 - 0.5 && a.y0 < b.y1 - 0.5 && b.y0 < a.y1 - 0.5;
        let holds = |a: &Rect, b: &Rect| a.x0 <= b.x0 + 0.5 && a.y0 <= b.y0 + 0.5 && a.x1 >= b.x1 - 0.5 && a.y1 >= b.y1 - 0.5;
        meet && !holds(a, b) && !holds(b, a)
    };
    // Desktop widths, a phone portrait, a narrow phone, and a phone in landscape (short height).
    for (width, height) in [(1360f32, 900f32), (1100., 900.), (900., 900.), (390., 700.), (320., 700.), (800., 400.)] {
        for (scene, setup) in SCENES {
            let mut shell_slot = None;
            let (_, vcx) = cx.add_window_view(|window, cx| {
                let shell = cx.new(|cx| EditorShell::with_vault(showcase_document(), None, window, cx));
                shell_slot = Some(shell.clone());
                Root::new(shell, window, cx)
            });
            let shell = shell_slot.expect("editor opened");
            vcx.simulate_resize(size(px(width), px(height)));
            vcx.update(|window, cx| {
                shell.update(cx, |s, cx| {
                    s.set_caret_for_test(DocPos::at(0, 2), window, cx);
                    setup(s, window, cx);
                    cx.notify();
                })
            });
            if scene == "find with a match" {
                vcx.dispatch_action(everyword_app::Find);
                vcx.simulate_input("stage");
            }
            vcx.simulate_accessibility_activation();
            for _ in 0..3 {
                vcx.update(|window, cx| window.draw(cx).clear(cx));
                vcx.run_until_parked();
            }
            let scale = f64::from(vcx.update(|window, _| window.scale_factor()));
            let mut nodes = std::collections::HashMap::new();
            for update in vcx.a11y_tree_updates() {
                nodes.extend(update.nodes.iter().cloned());
            }
            let controls: Vec<(String, Rect)> = nodes
                .values()
                .filter(|n| n.role() != Role::Splitter)
                .filter_map(|n| {
                    let b = n.bounds()?;
                    let rect = Rect { x0: b.x0 / scale, y0: b.y0 / scale, x1: b.x1 / scale, y1: b.y1 / scale };
                    Some((format!("{:?} {:?}", n.role(), n.label().unwrap_or_default()), rect))
                })
                .collect();
            if scene == "find with a match" {
                assert!(
                    controls.iter().any(|(name, _)| name.contains("Text format")),
                    "{width}px: the find's match raises the selection bar"
                );
            }
            if width < 760. {
                // Phone width: the bar's overflow menu replaces the insert cluster, and the
                // docked panels start shut behind their bar toggles (no inspector controls).
                assert!(
                    controls.iter().any(|(name, _)| name.contains("More actions")),
                    "{width}px {scene}: the compact bar shows its overflow menu"
                );
                assert!(
                    !controls.iter().any(|(name, _)| name.contains("Font size in points")),
                    "{width}px {scene}: the inspector starts shut on a phone width"
                );
            }
            // Scroll containers' rects: content below a container's own bottom edge is
            // clipped visually (a11y bounds are unclipped), so it cannot collide with
            // anything outside — exempt container-relative below-fold rects from pair checks.
            let scrolls: Vec<&Rect> = controls
                .iter()
                .filter(|(name, _)| name.starts_with("ScrollView"))
                .map(|(_, r)| r)
                .collect();
            let below_fold = |r: &Rect| {
                scrolls.iter().any(|s| {
                    r.x0 >= s.x0 - 0.5 && r.x1 <= s.x1 + 0.5 && r.y0 >= s.y0 - 0.5 && r.y1 > s.y1 + 0.5
                })
            };
            for (i, (a_name, a)) in controls.iter().enumerate() {
                assert!(
                    a.x0 >= -0.5 && a.x1 <= f64::from(width) + 0.5,
                    "{width}px {scene}: {a_name} {a:?} leaves the window"
                );
                // No vertical bound check: controls below the fold inside a scrolling panel
                // legitimately carry bounds past the viewport (clipped visually, reachable
                // by scrolling). Horizontal must always fit — our scroll views are vertical.
                for (b_name, b) in &controls[i + 1..] {
                    if below_fold(a) || below_fold(b) {
                        continue;
                    }
                    assert!(!partly(a, b), "{width}px {scene}: {a_name} {a:?} overlaps {b_name} {b:?}");
                }
            }
        }
    }
}
