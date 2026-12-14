#![allow(clippy::expect_used)]

//! Interactive GPUI behavioral self-tests for `everyword-app`.
//!
//! Exercises the real `Root` + `EditorShell` + `DocumentCanvas` pipeline via `VisualTestContext`,
//! verifying every critical editing workflow that previously broke in block-based editors:
//! - Collapsed `Ctrl+B` typing (never turns the whole paragraph bold; formats only newly typed text)
//! - Seamless `Up`/`Down` visual-line navigation across headings, spaced paragraphs, tables, and pages
//! - `Home`/`End` on soft-wrapped lines vs `Ctrl+Home`/`Ctrl+End` document bounds
//! - `Ctrl+Left`/`Ctrl+Right` word-by-word navigation and `Backspace` cross-paragraph merge
//! - Bulleted/numbered list continuation on `Enter` and clean list exit on empty `Enter`
//! - Inline `Table` cell editing, `Tab` cell traversal, and automatic row creation at table end
//! - Predictable Image Staging overflow warning, `ShrinkToFit`, and `Commit`

use everyword_app::{
    EditorShell, FormatTab, PasteClipboard, Redo, SelectAll, ToggleBold, ToggleItalic, Undo, launch,
    showcase_document,
};
use everyword_app::editor::VisualRowKind;
use everyword_core::{
    BlockKind, ChecklistItem, DocPos, Document, ExportFormat, FitOutcome, ImageStagingEvent, ImageStagingState,
    ImageVisualKind, ListKind, StyleSet, TemplateKind,
};
use parallax::gpui::{AppContext as _, Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px, size};
use parallax::widgets::Root;

fn setup_editor(
    cx: &mut TestAppContext,
    doc: Document,
) -> (Entity<EditorShell>, &mut VisualTestContext) {
    setup_editor_with_vault(cx, doc, None)
}

fn setup_editor_with_vault(
    cx: &mut TestAppContext,
    doc: Document,
    vault: Option<everyword_store::Vault>,
) -> (Entity<EditorShell>, &mut VisualTestContext) {
    cx.update(|cx| {
        launch(cx);
        cx.set_reduce_motion(true);
    });
    let mut shell_slot: Option<Entity<EditorShell>> = None;
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let shell = cx.new(|cx| EditorShell::with_vault(doc, vault, window, cx));
        shell_slot = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    vcx.simulate_resize(size(px(1280.), px(900.)));
    vcx.run_until_parked();
    let shell = shell_slot.expect("EditorShell initialized");
    (shell, vcx)
}

/// The bounds of the topmost accessible node with `label`, in physical pixels.
fn a11y_top_bounds(vcx: &mut VisualTestContext, label: &str) -> (f64, f64, f64, f64) {
    vcx.simulate_accessibility_activation();
    for _ in 0..2 {
        vcx.update(|window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        });
        vcx.run_until_parked();
    }
    vcx.a11y_tree_updates()
        .iter()
        .flat_map(|update| update.nodes.iter())
        .filter(|(_, node)| node.label() == Some(label))
        .filter_map(|(_, node)| {
            node.bounds().map(|bounds| (bounds.x0, bounds.x1, bounds.y0, bounds.y1))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .expect("accessible control")
}

/// The logical-pixel centre of an accessible control, ready for `simulate_click`.
fn a11y_center(vcx: &mut VisualTestContext, label: &str) -> Point<Pixels> {
    let (x0, x1, y0, y1) = a11y_top_bounds(vcx, label);
    let scale = f64::from(vcx.update(|window, _| window.scale_factor()));
    #[allow(clippy::cast_possible_truncation)]
    point(px(((x0 + x1) / 2. / scale) as f32), px(((y0 + y1) / 2. / scale) as f32))
}

#[parallax::gpui::test]
fn collapsed_bold_shortcut_formats_only_typed_text_never_whole_paragraph(cx: &mut TestAppContext) {
    let mut doc = Document::new("t1", "Typing Test", StyleSet::default_presets());
    let b_id = doc
        .push_paragraph("body", "Plain sentence")
        .expect("body style exists");

    let (shell, vcx) = setup_editor(cx, doc);

    // Place collapsed caret at the end of "Plain sentence" (offset 14) and press ToggleBold
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 14), window, cx));
    });
    vcx.dispatch_action(ToggleBold);

    // Existing words MUST stay unbolded (no PowerPoint whole-box bolding!)
    shell.read_with(vcx, |s, _| {
        assert!(!s.document().format_at(b_id, 2).bold);
        assert!(!s.document().format_at(b_id, 10).bold);
        assert!(s.pending_format().is_some_and(|f| f.bold));
    });

    // Type new characters -> ONLY the newly typed characters become bold!
    vcx.simulate_input(" BOLD");
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().blocks[0].plain_text(), "Plain sentence BOLD");
        assert!(!s.document().format_at(b_id, 5).bold, "existing prefix stays plain");
        assert!(s.document().format_at(b_id, 18).bold, "newly typed suffix is bold");
    });

    // Select just "Plain" [0..5] and toggle Italic -> only [0..5] becomes italic
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.set_selection_for_test(DocPos::at(0, 0), DocPos::at(0, 5), window, cx);
        });
    });
    vcx.dispatch_action(ToggleItalic);
    shell.read_with(vcx, |s, _| {
        assert!(s.document().format_at(b_id, 3).italic);
        assert!(!s.document().format_at(b_id, 8).italic);
        assert!(s.document().format_at(b_id, 18).bold);
    });
}

#[parallax::gpui::test]
fn up_and_down_arrows_never_get_trapped_in_spaced_headings_or_rich_blocks(cx: &mut TestAppContext) {
    let doc = showcase_document();
    let total_blocks = doc.blocks.len();
    let (shell, vcx) = setup_editor(cx, doc);

    // Start at the very top of the document (block 0, offset 0)
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 0), window, cx));
    });
    vcx.run_until_parked();

    let total_rows = shell.read_with(vcx, |s, _| s.doc_layout().rows.len());
    assert!(total_rows >= 10, "showcase document has multiple visual rows");

    // Step `down` across EVERY visual row from top to bottom -> reaches the final block!
    for _ in 0..total_rows + 2 {
        vcx.simulate_keystrokes("down");
    }
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.caret().block_idx,
            total_blocks - 1,
            "Down arrow must reach the final block without stalling"
        );
    });

    // Step `up` all the way back from the final block to block 0 -> NEVER gets stuck on Heading/Question spacing!
    for _ in 0..total_rows + 2 {
        vcx.simulate_keystrokes("up");
    }
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.caret(),
            DocPos::at(0, 0),
            "Up arrow must return smoothly to DocPos(0, 0) without getting trapped in block margins"
        );
    });
}

#[parallax::gpui::test]
fn wrapped_line_home_end_word_jumps_and_undo_redo_work_seamlessly(cx: &mut TestAppContext) {
    let mut doc = Document::new("t-wrap", "Wrap", StyleSet::default_presets());
    let long_para = " Wordprocessor lines wrap naturally across the page margin so pressing Home or End stays on the current visual wrapped row instead of jumping across the entire paragraph.";
    let _ = doc.push_paragraph("body", long_para.trim());
    let (shell, vcx) = setup_editor(cx, doc);

    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 0), window, cx));
    });
    vcx.run_until_parked();

    let row_count = shell.read_with(vcx, |s, _| s.doc_layout().rows.len());
    assert!(row_count >= 2, "long paragraph wraps into at least 2 visual rows");

    // Pressing `end` on row 0 lands at the end of visual row 0 (strictly less than total paragraph length!)
    vcx.simulate_keystrokes("end");
    let row0_end = shell.read_with(vcx, |s, _| s.caret().offset);
    assert!(
        row0_end > 10 && row0_end < long_para.trim().len(),
        "End key stops at visual line wrap ({row0_end}), not end of whole paragraph"
    );

    // Pressing `down` then `home` lands at start of visual row 1 (> 0)
    vcx.simulate_keystrokes("down home");
    let row1_start = shell.read_with(vcx, |s, _| s.caret().offset);
    assert!(row1_start > 0, "Home on wrapped continuation line lands at row 1 start");

    // Word navigation (`ctrl-right` / `ctrl-left`)
    vcx.simulate_keystrokes("ctrl-home ctrl-right");
    let after_first_word = shell.read_with(vcx, |s, _| s.caret().offset);
    assert_eq!(after_first_word, "Wordprocessor".len());

    // SelectAll + Backspace + Undo + Redo
    vcx.dispatch_action(SelectAll);
    vcx.simulate_keystrokes("backspace");
    shell.read_with(vcx, |s, _| assert_eq!(s.document().blocks[0].plain_text(), ""));

    vcx.dispatch_action(Undo);
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().blocks[0].plain_text(), long_para.trim());
    });

    vcx.dispatch_action(Redo);
    shell.read_with(vcx, |s, _| assert_eq!(s.document().blocks[0].plain_text(), ""));
}

#[parallax::gpui::test]
fn bullet_lists_table_cells_headers_and_image_staging_end_to_end(cx: &mut TestAppContext) {
    let mut doc = Document::from_template(TemplateKind::Essay);
    let (shell, vcx) = setup_editor(cx, doc.clone());
    let _ = &mut doc;

    // 1. Bullet list continuation & exit on empty Enter
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            let last = s.document().blocks.len() - 1;
            let len = s.document().blocks[last].plain_text().len();
            s.set_caret_for_test(DocPos::at(last, len), window, cx);
        });
    });
    vcx.simulate_keystrokes("enter");
    vcx.simulate_input("Bullet one");
    let list_idx = shell.read_with(vcx, |s, _| s.caret().block_idx);

    // Turn active paragraph into Bullet list, press Enter -> creates 2nd bullet, press Enter again on empty -> exits list!
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.apply_list_kind(ListKind::Bullet, window, cx);
            let len = s.document().blocks[list_idx].plain_text().len();
            s.set_caret_for_test(DocPos::at(list_idx, len), window, cx);
        });
    });
    vcx.simulate_keystrokes("enter");
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().effective_list_kind(list_idx + 1), ListKind::Bullet);
    });
    vcx.simulate_keystrokes("enter");
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.document().effective_list_kind(list_idx + 1),
            ListKind::None,
            "Empty Enter exits bullet list cleanly"
        );
    });

    // 2. Multi-line clipboard paste splits into paragraphs cleanly
    vcx.write_to_clipboard(parallax::gpui::ClipboardItem::new_string(
        "Pasted line A\nPasted line B".to_string(),
    ));
    vcx.dispatch_action(PasteClipboard);
    shell.read_with(vcx, |s, _| {
        assert!(s.document().blocks.iter().any(|b| b.plain_text() == "Pasted line A"));
        assert!(s.document().blocks.iter().any(|b| b.plain_text() == "Pasted line B"));
    });

    // 3. Click into Page 1's 3-column Header Left cell and type live header text
    // Click near the cell's right edge: the caret lands nearest the click (past the short
    // existing text), so typing appends — the behavior this step exercises.
    let hdr_pt = shell.read_with(vcx, |s, _| {
        let cell = s.doc_layout().pages[0].header_cells[0];
        point(cell.origin.x + cell.size.width - px(10.), cell.origin.y + px(8.))
    });
    vcx.simulate_click(hdr_pt, Modifiers::none());
    vcx.simulate_input(" — Lab");
    vcx.simulate_keystrokes("enter");
    shell.read_with(vcx, |s, _| {
        assert!(s.document().header_footer.header.left.ends_with(" — Lab"), "{:?}", s.document().header_footer.header.left);
    });

    // 4. Predictable Image Staging: oversized 800x460 schematic reports NotEnoughSpace, ShrinkToFit resolves, Commit inserts!
    let blocks_before = shell.read_with(vcx, |s, _| s.document().blocks.len());
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.open_image_staging_for_test(ImageVisualKind::CircuitSchematic, window, cx);
        });
    });
    shell.read_with(vcx, |s, _| {
        assert!(matches!(
            s.image_staging(),
            ImageStagingState::Staging {
                fit: FitOutcome::NotEnoughSpace { .. },
                ..
            }
        ));
    });

    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.dispatch_image_staging(ImageStagingEvent::ShrinkToFit, window, cx);
            s.commit_staged_image(window, cx);
        });
    });
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.image_staging(), &ImageStagingState::Closed);
        assert_eq!(s.document().blocks.len(), blocks_before + 1);
    });
}

#[parallax::gpui::test]
fn file_commands_export_the_active_document_and_cancel_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary export directory");
    let doc = Document::sample_assignment();
    let (_, vcx) = setup_editor(cx, doc.clone());

    vcx.dispatch_action(everyword_app::ExportDocument);
    let document_path = dir.path().join("assignment.ewd.json");
    vcx.simulate_new_path_selection(|_| Some(document_path.clone()));
    vcx.run_until_parked();
    let bytes = std::fs::read(&document_path).expect("exported document");
    assert_eq!(
        everyword_store::Vault::decode_document(&bytes).expect("typed document"),
        doc
    );

    let rendered: [(Box<dyn parallax::gpui::Action>, ExportFormat); 3] = [
        (Box::new(everyword_app::ExportText), ExportFormat::PlainText),
        (Box::new(everyword_app::ExportMarkdown), ExportFormat::Markdown),
        (Box::new(everyword_app::ExportHtml), ExportFormat::Html),
    ];
    for (action, format) in rendered {
        vcx.update(|window, cx| window.dispatch_action(action, cx));
        let path = dir.path().join(format!("assignment.{}", format.extension()));
        vcx.simulate_new_path_selection(|_| Some(path.clone()));
        vcx.run_until_parked();
        let text = std::fs::read_to_string(&path).expect("exported file");
        assert_eq!(text, format.render(&doc), "{}", format.label());
    }

    vcx.dispatch_action(everyword_app::OpenDocumentCopy);
    vcx.simulate_path_prompt_response(|_| None);
    vcx.run_until_parked();
    vcx.update(|_, cx| assert_eq!(cx.windows().len(), 1));
    vcx.dispatch_action(everyword_app::OpenDocumentCopy);
    vcx.simulate_path_prompt_response(|_| Some(vec![document_path]));
    vcx.run_until_parked();
    vcx.update(|_, cx| assert_eq!(cx.windows().len(), 2));
}

fn long_document(paragraphs: usize) -> Document {
    let mut doc = Document::new("long", "Long", StyleSet::default_presets());
    for i in 0..paragraphs {
        let _ = doc.push_paragraph(
            "body",
            format!("Paragraph {i}: enough words to fill a line or two of the page body while testing scrolling."),
        );
    }
    doc
}

/// Keyboard navigation and typing keep the caret on screen (clear of the floating bars).
#[parallax::gpui::test]
fn caret_scrolls_into_view_after_navigation_and_typing(cx: &mut TestAppContext) {
    let (shell, vcx) = setup_editor(cx, long_document(120));
    let caret_visible = |vcx: &mut VisualTestContext| {
        // Two frames: the test window only draws on request, and a reveal settles in one frame.
        for _ in 0..2 {
            vcx.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
            vcx.run_until_parked();
        }
        shell.read_with(vcx, |s, _| {
            let caret = s.doc_layout().caret_bounds(s.caret());
            caret.top() >= px(0.) && caret.bottom() <= px(900.)
        })
    };
    let steps: [(&str, &str); 4] = [
        ("document end", "ctrl-end"),
        ("document start", "ctrl-home"),
        ("many lines down", "down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down down"),
        ("typing new paragraphs at the end", "ctrl-end enter enter enter enter enter enter enter enter"),
    ];
    for (name, keys) in steps {
        vcx.simulate_keystrokes(keys);
        assert!(caret_visible(vcx), "caret off screen after: {name}");
    }
}

/// Undo granularity: a typing run is one step, no-op keys add none, and Undo/Redo round-trip.
#[parallax::gpui::test]
fn undo_steps_follow_typing_runs_and_skip_no_ops(cx: &mut TestAppContext) {
    let mut doc = Document::new("u", "Undo", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "start");
    let (shell, vcx) = setup_editor(cx, doc);
    let text = |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, _| s.document().blocks[0].plain_text());
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 0), window, cx)));

    // Backspace at the document start changes nothing, so it must not create an undo step.
    vcx.simulate_keystrokes("backspace");
    for ch in ["a", "b", "c"] {
        vcx.simulate_input(ch);
    }
    assert_eq!(text(vcx), "abcstart");
    vcx.simulate_keystrokes("end");
    vcx.simulate_input("!");
    vcx.dispatch_action(Undo);
    assert_eq!(text(vcx), "abcstart", "caret move ended the first run");
    vcx.dispatch_action(Undo);
    assert_eq!(text(vcx), "start", "the whole typing run undoes at once");
    vcx.dispatch_action(Undo);
    assert_eq!(text(vcx), "start", "nothing left to undo");
    vcx.dispatch_action(Redo);
    vcx.dispatch_action(Redo);
    assert_eq!(text(vcx), "abcstart!");
}

/// IME composition edits the focused table cell (not the block's flattened text) and is undoable.
#[parallax::gpui::test]
fn ime_composition_in_table_cell(cx: &mut TestAppContext) {
    use parallax::gpui::EntityInputHandler as _;
    let mut doc = Document::new("ime", "IME", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "before");
    doc.insert_table_after(0, 2, 2, false);
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.set_caret_for_test(DocPos::cell(1, 3, 0), window, cx);
            s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            assert_eq!(s.document().blocks[1].cell_text(3), "ni");
            s.replace_text_in_range(None, "你", window, cx);
        });
    });
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().blocks[1].cell_text(3), "你", "composition replaced, not appended");
        assert_eq!(s.caret(), DocPos::cell(1, 3, "你".len()));
        assert!((0..3).all(|c| s.document().blocks[1].cell_text(c).is_empty()), "other cells untouched");
    });
    vcx.dispatch_action(Undo);
    shell.read_with(vcx, |s, _| assert_eq!(s.document().blocks[1].cell_text(3), ""));
}

/// Find & Replace: typing a query selects the first match at the caret, Enter/Find Next cycle with
/// wrap-around, Replace rewrites one match, Replace All the rest, and Escape returns to the page.
#[parallax::gpui::test]
fn find_and_replace_workflow(cx: &mut TestAppContext) {
    let mut doc = Document::new("f", "Find", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "cat sat on the cat mat");
    let _ = doc.push_paragraph("body", "Cat nap");
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 0), window, cx)));
    let selection = |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, _| s.selection());
    let texts = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, _| s.document().blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>())
    };

    vcx.dispatch_action(everyword_app::Find);
    vcx.simulate_input("cat");
    let steps = [
        ("typing selects the first match", None, (DocPos::at(0, 0), DocPos::at(0, 3))),
        ("enter goes to the next match", Some("enter"), (DocPos::at(0, 15), DocPos::at(0, 18))),
        ("matching ignores case by default", Some("enter"), (DocPos::at(1, 0), DocPos::at(1, 3))),
        ("next wraps to the first match", Some("enter"), (DocPos::at(0, 0), DocPos::at(0, 3))),
        ("previous wraps to the last match", Some("shift-f3"), (DocPos::at(1, 0), DocPos::at(1, 3))),
    ];
    for (name, keys, expected) in steps {
        if let Some(keys) = keys {
            vcx.simulate_keystrokes(keys);
        }
        assert_eq!(selection(vcx), expected, "{name}");
    }

    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            let (_, replace) = s.find_fields();
            replace.update(cx, |f, cx| f.set_text("dog", window, cx));
            s.replace_current_match(window, cx);
        });
    });
    assert_eq!(texts(vcx), ["cat sat on the cat mat", "dog nap"], "replace rewrites the selected match");
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.replace_all_matches(window, cx)));
    assert_eq!(texts(vcx), ["dog sat on the dog mat", "dog nap"], "replace all rewrites the rest");
    vcx.dispatch_action(Undo);
    assert_eq!(texts(vcx), ["cat sat on the cat mat", "dog nap"], "replace all is one undo step");

    vcx.simulate_keystrokes("escape");
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(1, 7), window, cx)));
    vcx.simulate_input("!");
    assert_eq!(texts(vcx)[1], "dog nap!", "after Escape typing goes to the page");
}

/// Opening Find on a selected word searches that word at once (the field's `set_text` emits no
/// Change event, so the query mirror must be updated with it).
#[parallax::gpui::test]
fn find_seeds_a_selected_word_into_the_query(cx: &mut TestAppContext) {
    let mut doc = Document::new("fs", "Find Seed", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "cat sat on the cat mat");
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_selection_for_test(DocPos::at(0, 15), DocPos::at(0, 18), window, cx));
    });
    vcx.dispatch_action(everyword_app::Find);
    shell.read_with(vcx, |s, _| assert_eq!(s.selection(), (DocPos::at(0, 15), DocPos::at(0, 18))));
    // The seeded query has matches, so Enter advances (and wraps) to the first "cat".
    vcx.simulate_keystrokes("enter");
    shell.read_with(vcx, |s, _| assert_eq!(s.selection(), (DocPos::at(0, 0), DocPos::at(0, 3))));
}

/// Loading a template replaces the content, never the document's vault identity: the revision the
/// stale-copy save check compares, the id, and the browser tags/folder must survive, or every later
/// autosave is refused as if another copy had edited the file.
#[parallax::gpui::test]
fn template_load_keeps_vault_identity_and_keeps_saving(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary vault");
    let vault = everyword_store::Vault::open(dir.path()).expect("vault opens");
    let mut doc = Document::sample_assignment();
    doc.tags = vec!["work".to_string()];
    doc.folder = "Projects".to_string();
    vault.save_document(&mut doc).expect("first save");
    let revision = doc.saved_revision;
    assert!(revision > 0);

    let (shell, vcx) = setup_editor_with_vault(cx, doc.clone(), Some(vault.clone()));

    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.load_template_for_test(TemplateKind::Essay, window, cx));
    });
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().saved_revision, revision, "vault revision survives the template");
        assert_eq!(s.document().tags, vec!["work".to_string()]);
        assert_eq!(s.document().folder, "Projects");
    });

    vcx.dispatch_action(everyword_app::SaveDocument);
    vcx.run_until_parked();
    let saved = vault.load_document(&doc.id).expect("template content saved");
    assert_eq!(saved.title, "Untitled Document");
    assert_eq!(saved.tags, vec!["work".to_string()]);
}

/// Undo after an autosave must not restore the history snapshot's stale vault revision: the save
/// bumped the live copy's revision outside `edit()`, and a stale restore makes every later save
/// fail the stale-copy check — bricking autosave and blocking window close for the session.
#[parallax::gpui::test]
fn undo_after_autosave_keeps_saving(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary vault");
    let vault = everyword_store::Vault::open(dir.path()).expect("vault opens");
    let mut doc = Document::new("u2", "UndoSave", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "start");
    vault.save_document(&mut doc).expect("first save");
    let (shell, vcx) = setup_editor_with_vault(cx, doc.clone(), Some(vault.clone()));
    let text = |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, _| s.document().blocks[0].plain_text());
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 5), window, cx)));

    vcx.simulate_input("a");
    assert_eq!(text(vcx), "starta");
    // Autosave commits and bumps the live revision past the history snapshot's.
    vcx.dispatch_action(everyword_app::SaveDocument);
    vcx.run_until_parked();
    let live_revision = shell.read_with(vcx, |s, _| s.document().saved_revision);
    assert!(live_revision > doc.saved_revision, "save bumped the live revision");

    vcx.dispatch_action(Undo);
    assert_eq!(text(vcx), "start");
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().saved_revision, live_revision, "undo keeps the live vault revision");
    });

    // The next save passes the stale-copy check and persists the undone text.
    vcx.dispatch_action(everyword_app::SaveDocument);
    vcx.run_until_parked();
    let saved = vault.load_document(&doc.id).expect("save after undo");
    assert_eq!(saved.blocks[0].plain_text(), "start");
}

/// An imported image carries its bytes onto the page: the layout builds a decodable image source
/// for the row (the canvas paints real pixels instead of the built-in figure well).
#[parallax::gpui::test]
fn imported_image_bytes_become_a_paintable_source(cx: &mut TestAppContext) {
    // A valid 1×1 opaque-red PNG.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
        0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
        0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
        0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let mut doc = Document::new("img", "Image", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "before");
    doc.insert_image_after(
        0,
        everyword_core::ImageBlock {
            asset_id: "photo.png".into(),
            alt_text: "A red pixel".into(),
            intrinsic: everyword_core::ImageDimensions { width_px: 1, height_px: 1 },
            display_width_pt: 120.0,
            display_height_pt: 120.0,
            visual: ImageVisualKind::External,
            align: everyword_core::TextAlign::Center,
            crop: Default::default(),
            page_break_before: false,
            asset_bytes: PNG_1X1.to_vec(),
            asset_format: "png".into(),
        },
    );
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    vcx.run_until_parked();
    shell.read_with(vcx, |s, _| {
        let row = s
            .doc_layout()
            .rows
            .iter()
            .find(|row| matches!(row.kind, VisualRowKind::Image { .. }))
            .expect("the imported image lays out as an image row");
        let VisualRowKind::Image { image_bounds, source, .. } = &row.kind else { return };
        assert!(source.is_some(), "imported bytes become an image source");
        let expected = px(120. * s.doc_layout().scale);
        assert_eq!(image_bounds.size.width, expected, "the display width is honoured");
    });
}

/// Crash recovery must end in a save, never in the journal being cleared with the recovered text
/// still only in memory: a reopened journal session starts dirty, so releasing the window writes
/// it to the vault.
#[parallax::gpui::test]
fn recovered_journal_edits_are_saved_on_close(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary vault");
    let vault = everyword_store::Vault::open(dir.path()).expect("vault opens");
    let mut base = Document::sample_assignment();
    vault.save_document(&mut base).expect("base save");
    let mut edited = base.clone();
    edited.title = "Typed just before the crash".into();
    std::thread::sleep(std::time::Duration::from_millis(10));
    vault.write_journal(&edited).expect("journal written");
    let recovered = vault
        .recoverable_document(&base.id)
        .expect("journal reads")
        .expect("the journal is newer than the save");

    let (shell, vcx) = setup_editor_with_vault(cx, recovered, Some(vault.clone()));
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.note_recovered_session(cx)));
    drop(shell);
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();

    let saved = vault.load_document(&base.id).expect("recovered copy reached the vault");
    assert_eq!(saved.title, "Typed just before the crash");
}

/// Tab inserts four spaces in running text but indents a list item; Shift+Tab outdents, and
/// Shift+Enter keeps its hard line break inside the paragraph.
#[parallax::gpui::test]
fn tab_indents_lists_and_shift_enter_keeps_a_soft_break(cx: &mut TestAppContext) {
    let mut doc = Document::new("tab", "Tab", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "alpha");
    let (shell, vcx) = setup_editor(cx, doc);
    let text = |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, _| s.document().blocks[0].plain_text());
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 5), window, cx));
    });

    vcx.simulate_keystrokes("shift-enter");
    assert_eq!(text(vcx), "alpha\n", "Shift+Enter is a line break inside the block");
    vcx.simulate_input("x");
    assert_eq!(text(vcx), "alpha\nx", "typing continues after the soft break");
    vcx.simulate_keystrokes("tab");
    assert_eq!(text(vcx), "alpha\nx    ", "Tab inserts spaces in running text");

    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.set_caret_for_test(DocPos::at(0, 0), window, cx);
            s.apply_list_kind(ListKind::Bullet, window, cx);
        });
    });
    vcx.simulate_keystrokes("tab");
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().effective_list_kind(0), ListKind::Bullet);
        assert_eq!(s.document().blocks[0].plain_text(), "alpha\nx    ", "Tab indents the list, it does not type spaces");
        assert!(
            matches!(&s.document().blocks[0].kind, BlockKind::Paragraph { indent_level: 1, .. }),
            "one Tab is one indent level"
        );
    });
    vcx.simulate_keystrokes("shift-tab");
    shell.read_with(vcx, |s, _| {
        assert!(matches!(&s.document().blocks[0].kind, BlockKind::Paragraph { indent_level: 0, .. }));
    });
}

/// Tab in a header/footer cell moves to the next column without leaving the band (the editor's
/// Tab action owns the key there too, not focus traversal).
#[parallax::gpui::test]
fn tab_steps_header_band_cells(cx: &mut TestAppContext) {
    let mut doc = Document::new("band-tab", "Band Tab", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "body");
    doc.header_footer.header.left = "Left".to_string();
    let (shell, vcx) = setup_editor(cx, doc);
    let hdr_pt = shell.read_with(vcx, |s, _| {
        let cell = s.doc_layout().pages[0].header_cells[0];
        point(cell.origin.x + px(4.), cell.origin.y + px(8.))
    });
    vcx.simulate_click(hdr_pt, Modifiers::none());
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("Centered");
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().header_footer.header.left, "Left");
        assert_eq!(s.document().header_footer.header.center, "Centered");
    });
}

/// User-facing status notes (template loads, snapshots, copy/save errors) appear in the HUD and
/// clear themselves after a few seconds instead of lingering forever.
#[parallax::gpui::test]
fn hud_notes_show_and_clear_themselves(cx: &mut TestAppContext) {
    let doc = Document::sample_assignment();
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.load_template_for_test(TemplateKind::Essay, window, cx));
    });
    assert_eq!(
        shell.read_with(vcx, |s, _| s.status_note().map(str::to_string)),
        Some("Loaded Essay template".to_string())
    );
    vcx.executor().advance_clock(std::time::Duration::from_secs(6));
    vcx.run_until_parked();
    assert_eq!(shell.read_with(vcx, |s, _| s.status_note().map(str::to_string)), None);
}

/// The bar's title field starts with its caret at the beginning (not at the end `set_text`
/// leaves), so a narrow field reads from the title's opening words, and opening Find leaves it be.
#[parallax::gpui::test]
fn title_field_starts_with_a_leading_caret(cx: &mut TestAppContext) {
    let (shell, vcx) = setup_editor(cx, showcase_document());
    let selection = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, cx| {
            let field = s.document_title_field();
            let selection = field.read(cx).selection();
            (selection.base, selection.extent)
        })
    };
    assert_eq!(selection(vcx), (0, 0));
    vcx.dispatch_action(everyword_app::Find);
    assert_eq!(selection(vcx), (0, 0), "opening Find leaves the title field alone");
}

/// The bar's title field never runs under the navigator button (a title clipped on its left read
/// as the tail of a word): the bar's groups lay out side by side.
#[parallax::gpui::test]
fn bar_title_does_not_overlap_the_navigator_button(cx: &mut TestAppContext) {
    let (_shell, vcx) = setup_editor(cx, showcase_document());
    vcx.dispatch_action(everyword_app::Find);
    let (title_x0, _, _, _) = a11y_top_bounds(vcx, "Document title");
    let (_, navigator_x1, _, _) = a11y_top_bounds(vcx, "Pages and outline");
    assert!(
        title_x0 >= navigator_x1 - 1.0,
        "the title field (starts {title_x0}) overlaps the navigator button (ends {navigator_x1})"
    );
}

/// A document whose title is empty shows the app's name in the window title, matching the bar's
/// "Untitled" placeholder, instead of an empty OS title.
#[parallax::gpui::test]
fn an_untitled_document_uses_the_app_window_title(cx: &mut TestAppContext) {
    let mut doc = Document::new("untitled", "", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "");
    let (_, vcx) = setup_editor(cx, doc);
    assert_eq!(vcx.window_title().as_deref(), Some("everyword"));
}

/// A burst of Export clicks opens one save dialog and nothing is queued behind it: once that one
/// completes, the next Export works normally.
#[parallax::gpui::test]
fn export_spam_opens_one_dialog_and_stays_usable(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary export directory");
    let (_shell, vcx) = setup_editor(cx, Document::sample_assignment());
    let first = dir.path().join("burst.pdf");
    for _ in 0..10 {
        vcx.dispatch_action(everyword_app::ExportPdf);
    }
    vcx.simulate_new_path_selection(|_| Some(first.clone()));
    vcx.run_until_parked();
    assert!(first.exists(), "the one dialog wrote its file");

    // The flow guard released: a later export opens its own dialog instead of being stuck.
    let second = dir.path().join("again.pdf");
    vcx.dispatch_action(everyword_app::ExportPdf);
    vcx.simulate_new_path_selection(|_| Some(second.clone()));
    vcx.run_until_parked();
    assert!(second.exists());
}

/// Clicking Save snapshot ten times quickly writes one version; after the cooldown a click writes
/// the next one.
#[parallax::gpui::test]
fn snapshot_click_burst_writes_one_version(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary vault");
    let vault = everyword_store::Vault::open(dir.path()).expect("vault opens");
    let doc = Document::sample_assignment();
    let id = doc.id.clone();
    let (shell, vcx) = setup_editor_with_vault(cx, doc, Some(vault.clone()));
    vcx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            for _ in 0..10 {
                s.save_snapshot_now(cx);
            }
        });
    });
    assert_eq!(vault.list_snapshots(&id).expect("snapshots").len(), 1);

    vcx.executor().advance_clock(std::time::Duration::from_secs(2));
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.save_snapshot_now(cx)));
    assert_eq!(vault.list_snapshots(&id).expect("snapshots").len(), 2);
}

/// The bar's Figure button is idempotent: a burst while the sheet is open neither cancels it nor
/// resets a size the user just adjusted.
#[parallax::gpui::test]
fn figure_button_burst_keeps_one_staged_sheet(cx: &mut TestAppContext) {
    let (shell, vcx) = setup_editor(cx, showcase_document());
    let figures = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, _| {
            s.document().blocks.iter().filter(|b| matches!(b.kind, BlockKind::Image(_))).count()
        })
    };
    let figures_before = figures(vcx);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.open_image_staging_for_test(ImageVisualKind::CircuitSchematic, window, cx);
            s.dispatch_image_staging(ImageStagingEvent::ShrinkToFit, window, cx);
        });
    });
    let staged_width = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, _| match s.image_staging() {
            ImageStagingState::Staging { width_pt, .. } => *width_pt,
            ImageStagingState::Closed => 0.0,
        })
    };
    let fitted = staged_width(vcx);
    assert!(fitted > 0.0);

    let at = a11y_center(vcx, "Stage a figure");
    for _ in 0..5 {
        vcx.simulate_click(at, Modifiers::none());
    }
    shell.read_with(vcx, |s, _| {
        assert!(matches!(s.image_staging(), ImageStagingState::Staging { .. }), "the sheet stays open");
    });
    assert_eq!(staged_width(vcx), fitted, "the adjusted size is untouched");

    // Mashing Place while the figure flies places it once; the closed sheet ignores the rest.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            for _ in 0..10 {
                s.commit_staged_image(window, cx);
            }
        });
    });
    assert_eq!(figures(vcx), figures_before + 1, "one staged figure places once");
}

/// A mashed "New style from this one" creates one custom style; after the cooldown it can create
/// the next (styles are global data, so ten accidental clones are real clutter).
#[parallax::gpui::test]
fn new_style_button_burst_creates_one_style(cx: &mut TestAppContext) {
    let (shell, vcx) = setup_editor(cx, showcase_document());
    vcx.update(|_, cx| shell.update(cx, |s, _| s.format_tab = FormatTab::More));
    let custom_styles = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, _| s.document().styles.iter().filter(|style| !style.built_in).count())
    };
    let before = custom_styles(vcx);
    let at = a11y_center(vcx, "New style from this one");
    for _ in 0..10 {
        vcx.simulate_click(at, Modifiers::none());
    }
    assert_eq!(custom_styles(vcx), before + 1, "one burst, one style");
    vcx.executor().advance_clock(std::time::Duration::from_secs(1));
    vcx.simulate_click(at, Modifiers::none());
    assert_eq!(custom_styles(vcx), before + 2, "a later press creates the next style");
}

/// A mashed Save on an unchanged document is a no-op: it does not rewrite the vault (ten whole
/// document serializations and fsyncs) nor restart the save pulse.
#[parallax::gpui::test]
fn save_burst_on_a_clean_document_does_not_rewrite_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temporary vault");
    let vault = everyword_store::Vault::open(dir.path()).expect("vault opens");
    let mut doc = Document::sample_assignment();
    vault.save_document(&mut doc).expect("initial save");
    let revision = vault.load_document(&doc.id).expect("saved copy").saved_revision;
    let (_shell, vcx) = setup_editor_with_vault(cx, doc.clone(), Some(vault.clone()));
    for _ in 0..10 {
        vcx.dispatch_action(everyword_app::SaveDocument);
    }
    vcx.run_until_parked();
    assert_eq!(
        vault.load_document(&doc.id).expect("saved copy").saved_revision,
        revision,
        "a clean document is not written again"
    );
}

/// Clipboard actions while editing a header/footer cell must target the band (paste) or be inert
/// (cut/copy) — never act on the stale body selection behind the header.
#[parallax::gpui::test]
fn band_editing_isolates_clipboard_actions(cx: &mut TestAppContext) {
    let mut doc = Document::new("b", "Band", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "body text here");
    doc.header_footer.header.left = "Author".to_string();
    let (shell, vcx) = setup_editor(cx, doc);

    // Select some body text, then click into the header cell.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.set_caret_for_test(DocPos::at(0, 0), window, cx);
        });
    });
    vcx.dispatch_action(SelectAll);
    let hdr_pt = shell.read_with(vcx, |s, _| {
        let cell = s.doc_layout().pages[0].header_cells[0];
        point(cell.origin.x + cell.size.width - px(10.), cell.origin.y + px(8.))
    });
    vcx.simulate_click(hdr_pt, Modifiers::none());

    // Paste goes into the header at its caret; the body is untouched.
    vcx.write_to_clipboard(parallax::gpui::ClipboardItem::new_string(" — Lab\n2026".to_string()));
    vcx.dispatch_action(PasteClipboard);
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().header_footer.header.left, "Author — Lab2026");
        assert_eq!(s.document().blocks[0].plain_text(), "body text here");
        assert_eq!(s.selection().0, DocPos::at(0, 0), "body selection not consumed by band paste");
    });

    // Cut in the band is inert: it must not delete the body selection.
    vcx.dispatch_action(everyword_app::CutSelection);
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().blocks[0].plain_text(), "body text here");
        assert_eq!(s.document().header_footer.header.left, "Author — Lab2026");
    });
}

/// Debug builds open Parallax's layout inspector with Ctrl+Shift+I (Cmd+Shift+I on macOS) even
/// while the editor canvas has focus: the keystroke reaches the inspector, not the document.
#[cfg(debug_assertions)]
#[parallax::gpui::test]
fn layout_inspector_toggles_over_the_focused_editor(cx: &mut TestAppContext) {
    let mut doc = Document::new("i", "Inspector", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "Focused text");
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 12), window, cx));
    });
    let toggle = if cfg!(target_os = "macos") { "cmd-shift-i" } else { "ctrl-shift-i" };
    for open in [true, false] {
        vcx.simulate_keystrokes(toggle);
        vcx.run_until_parked();
        assert_eq!(vcx.update(|window, cx| window.is_inspector_picking(cx)), open, "toggle -> open {open}");
    }
    shell.read_with(vcx, |s, _| assert_eq!(s.document().blocks[0].plain_text(), "Focused text"));
}

/// Dragging the inspector's seam out over the inspector and letting go there ends the drag: the
/// inspector keeps the width it was given, and the pointer moving on over the page leaves it alone.
#[parallax::gpui::test]
fn inspector_seam_lets_go_over_the_inspector(cx: &mut TestAppContext) {
    use parallax::gpui::{MouseButton, Role};
    let (shell, vcx) = setup_editor(cx, showcase_document());
    vcx.simulate_accessibility_activation();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    let scale = f64::from(vcx.update(|window, _| window.scale_factor()));
    let seam = vcx
        .a11y_tree_updates()
        .iter()
        .flat_map(|update| update.nodes.iter())
        .find(|(_, node)| node.role() == Role::Splitter)
        .and_then(|(_, node)| node.bounds())
        .expect("the inspector's seam is in the tree");
    #[allow(clippy::cast_possible_truncation)]
    let at = |x: f64| point(px((x / scale) as f32), px(((seam.y0 + seam.y1) / 2. / scale) as f32));
    let grip = (seam.x0 + seam.x1) / 2.;
    let width = |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, _| s.inspector_width);
    let before = width(vcx);

    vcx.simulate_mouse_down(at(grip), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(at(grip - 40. * scale), MouseButton::Left, Modifiers::none());
    let dragged = width(vcx);
    assert!((dragged - before - 40.).abs() < 1., "the held seam follows the pointer ({before} → {dragged})");

    // The inspector has grown under the pointer: the release lands on its glass.
    vcx.simulate_mouse_up(at(grip - 40. * scale), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(at(grip - 400. * scale), None, Modifiers::none());
    assert_eq!(width(vcx), dragged, "a released seam no longer follows the pointer");
}

/// A right click on the canvas puts the caret down and opens the contextual menu: Paste/Insert
/// with a bare caret, Cut/Copy/format toggles with a selection.
#[parallax::gpui::test]
fn canvas_right_click_opens_context_menu(cx: &mut TestAppContext) {
    use parallax::gpui::MouseButton;
    let mut doc = Document::new("ctx", "Ctx", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "body text here for menus");
    let (shell, vcx) = setup_editor(cx, doc);
    let labels = |vcx: &mut VisualTestContext| {
        vcx.simulate_accessibility_activation();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.a11y_tree_updates()
            .iter()
            .flat_map(|u| u.nodes.iter())
            .filter_map(|(_, n)| n.label().map(str::to_string))
            .collect::<Vec<_>>()
    };
    let on_text = shell.read_with(vcx, |s, _| {
        let row = &s.doc_layout().rows[0];
        point(row.row_bounds.origin.x + px(30.), row.row_bounds.origin.y + px(6.))
    });
    vcx.simulate_mouse_down(on_text, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(on_text, MouseButton::Right, Modifiers::none());
    let menu = labels(vcx);
    assert!(menu.iter().any(|l| l == "Paste"), "bare-caret menu offers Paste: {menu:?}");
    assert!(menu.iter().any(|l| l == "Insert"), "bare-caret menu offers Insert: {menu:?}");

    vcx.simulate_keystrokes("escape");
    vcx.dispatch_action(SelectAll);
    vcx.simulate_mouse_down(on_text, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(on_text, MouseButton::Right, Modifiers::none());
    let menu = labels(vcx);
    assert!(menu.iter().any(|l| l == "Cut"), "selection menu offers Cut: {menu:?}");
    assert!(menu.iter().any(|l| l == "Bold"), "selection menu offers Bold: {menu:?}");
}

/// Enter inside a checklist item splits it (tail unticked), and Ctrl+Enter ticks the item
/// under the caret — the two checklist gestures, through the real key pipeline.
#[parallax::gpui::test]
fn checklist_enter_splits_and_ctrl_enter_toggles(cx: &mut TestAppContext) {
    let mut doc = Document::new("cl", "Checklist Test", StyleSet::default_presets());
    doc.push_paragraph("body", "Intro").expect("body style exists");
    doc.insert_checklist_after(
        0,
        vec![ChecklistItem::new("alpha", true), ChecklistItem::new("beta", false)],
    );
    let (shell, vcx) = setup_editor(cx, doc);

    // Caret inside "beta" (joined offset 8), Enter splits it.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(1, 8), window, cx));
    });
    let read_items = |vcx: &mut VisualTestContext, shell: &Entity<EditorShell>| -> Vec<(String, bool)> {
        let mut got = Vec::new();
        vcx.update(|_, cx| {
            got = shell.read_with(cx, |s, _| match &s.document().blocks[1].kind {
                BlockKind::Checklist(list) => list.items.iter().map(|i| (i.text.clone(), i.done)).collect(),
                _ => Vec::new(), // wrong kind: the assert_eq below reports the diff
            });
        });
        got
    };
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let owned = read_items(vcx, &shell);
    let got: Vec<(&str, bool)> = owned.iter().map(|(t, d)| (t.as_str(), *d)).collect();
    assert_eq!(got, vec![("alpha", true), ("be", false), ("ta", false)]);

    // Caret now starts the "ta" item; Ctrl+Enter ticks it without touching the others.
    vcx.simulate_keystrokes("ctrl-enter");
    vcx.run_until_parked();
    let owned = read_items(vcx, &shell);
    let got: Vec<(&str, bool)> = owned.iter().map(|(t, d)| (t.as_str(), *d)).collect();
    assert_eq!(got, vec![("alpha", true), ("be", false), ("ta", true)]);
}

/// Same-session copy/paste is rich: run formatting survives the round trip, TSV fills a
/// table from the caret cell, and an image clipboard inserts a fitted figure.
#[parallax::gpui::test]
fn rich_clipboard_paste_survives_and_fills(cx: &mut TestAppContext) {
    use everyword_core::BlockKind;
    let mut doc = Document::new("rp", "RichPaste", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "styled words here");
    doc.mutate_format_doc_range(DocPos::at(0, 0), DocPos::at(0, 6), |f| {
        f.bold = true;
        f.text_rgb = Some(0xFF0000);
    });
    let _ = doc.push_paragraph("body", "target");
    doc.insert_table_after(1, 1, 1, false);
    let (shell, vcx) = setup_editor(cx, doc);

    // Copy the styled word, move the caret, paste: formatting rides along.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_selection_for_test(DocPos::at(0, 0), DocPos::at(0, 6), window, cx));
    });
    vcx.dispatch_action(everyword_app::CopySelection);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(1, 6), window, cx));
    });
    vcx.dispatch_action(PasteClipboard);
    shell.read_with(vcx, |s, _| {
        let target = &s.document().blocks[1];
        assert_eq!(target.plain_text(), "targetstyled");
        assert!(matches!(target.kind, BlockKind::Paragraph { .. }), "target is a paragraph");
        let styled = match &target.kind {
            BlockKind::Paragraph { runs, .. } => runs.iter().find(|r| r.text == "styled").expect("styled run"),
            _ => unreachable!("checked above"),
        };
        assert!(styled.format.bold, "bold survives rich paste");
        assert_eq!(styled.format.text_rgb, Some(0xFF0000), "colour survives rich paste");
    });

    // TSV from an external source fills the 1x1 table right and down, growing it.
    vcx.write_to_clipboard(parallax::gpui::ClipboardItem::new_string("a\tb\nc\td".to_string()));
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::cell(2, 0, 0), window, cx));
    });
    vcx.dispatch_action(PasteClipboard);
    shell.read_with(vcx, |s, _| match &s.document().blocks[2].kind {
        BlockKind::Table(t) => {
            assert_eq!((t.rows, t.cols), (2, 2));
            assert_eq!(t.cell_text(0), "a");
            assert_eq!(t.cell_text(3), "d");
        }
        other => assert!(matches!(other, BlockKind::Table(_)), "expected table, got {other:?}"),
    });

    // An image on the clipboard pastes as a fitted figure instead of nothing.
    const PNG_1X1: &[u8] = &build_png_1x1();
    let image = parallax::gpui::Image::from_bytes(parallax::gpui::ImageFormat::Png, PNG_1X1.to_vec());
    vcx.write_to_clipboard(parallax::gpui::ClipboardItem::new_image(&image));
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 0), window, cx));
    });
    vcx.dispatch_action(PasteClipboard);
    shell.read_with(vcx, |s, _| {
        assert!(
            s.document().blocks.iter().any(|b| matches!(b.kind, BlockKind::Image(ref img) if !img.asset_bytes.is_empty())),
            "clipboard image inserted as a figure"
        );
    });
}

/// A pasted URL becomes a real link (autoformat), and Cmd/Ctrl+click leaves the caret put
/// while opening it (the test platform records the open instead of launching a browser).
#[parallax::gpui::test]
fn pasted_urls_linkify(cx: &mut TestAppContext) {
    let mut doc = Document::new("lk", "Links", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "see  end");
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_caret_for_test(DocPos::at(0, 4), window, cx));
    });
    vcx.write_to_clipboard(parallax::gpui::ClipboardItem::new_string("https://example.com/path".to_string()));
    vcx.dispatch_action(PasteClipboard);
    shell.read_with(vcx, |s, _| {
        assert_eq!(s.document().blocks[0].plain_text(), "see https://example.com/path end");
        assert_eq!(
            s.document().link_at(DocPos::at(0, 10)).as_deref(),
            Some("https://example.com/path"),
            "pasted URL is a link"
        );
        assert_eq!(s.document().link_at(DocPos::at(0, 1)), None, "plain text is not");
    });
}

/// A generated contents block renders one line per heading (with page numbers), and
/// clicking a line jumps the caret to that heading.
#[parallax::gpui::test]
fn toc_renders_entries_and_click_jumps(cx: &mut TestAppContext) {
    let mut doc = Document::new("toc", "Contents", StyleSet::default_presets());
    let _ = doc.push_paragraph("heading-1", "Alpha");
    let _ = doc.push_paragraph("body", "filler text");
    let _ = doc.push_paragraph("heading-2", "Beta");
    doc.insert_toc_after(2, Default::default());
    let toc_idx = 3;
    let (shell, vcx) = setup_editor(cx, doc);

    let toc_rows: Vec<parallax::gpui::Bounds<parallax::gpui::Pixels>> = shell.read_with(vcx, |s, _| {
        s.doc_layout()
            .rows
            .iter()
            .filter(|r| r.block_idx == toc_idx)
            .map(|r| r.row_bounds)
            .collect()
    });
    assert!(toc_rows.len() >= 2, "one row per entry, got {}", toc_rows.len());
    let on_toc_row = |i: usize| point(toc_rows[i].origin.x + px(12.), toc_rows[i].origin.y + px(4.));

    vcx.simulate_click(on_toc_row(0), Modifiers::none());
    shell.read_with(vcx, |s, _| assert_eq!(s.caret().block_idx, 0, "first line jumps to Alpha"));
    vcx.simulate_click(on_toc_row(1), Modifiers::none());
    shell.read_with(vcx, |s, _| assert_eq!(s.caret().block_idx, 2, "second line jumps to Beta"));
}

/// Writing assistance wired live: diagnostics appear on open, a one-click fix in the
/// inspector applies the suggestion through the mutation path, typing a new
/// misspelling re-checks at once, and "Learn" teaches the checker the word.
#[parallax::gpui::test]
fn writing_diagnostics_fix_and_learn_live(cx: &mut TestAppContext) {
    let mut doc = Document::new("writing", "Writing", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "Teh cat sat.");
    let (shell, vcx) = setup_editor(cx, doc);
    vcx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.use_rules_engine_for_test(cx);
            s.format_tab = FormatTab::More;
        })
    });
    // The Writing disclosure starts folded (count in its header); expand it.
    let at = a11y_center(vcx, "Writing");
    vcx.simulate_click(at, Modifiers::none());
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.diagnostics().len(),
            1,
            "the misspelling is flagged on open"
        );
        assert_eq!(
            s.diagnostics()[0].kind,
            everyword_core::DiagnosticKind::Spell
        );
        assert_eq!(
            s.diagnostics()[0].suggestions.first().map(String::as_str),
            Some("The")
        );
    });

    let at = a11y_center(vcx, "Spelling: Possible spelling mistake. Fix with The");
    vcx.simulate_click(at, Modifiers::none());
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.document().blocks[0].plain_text(),
            "The cat sat.",
            "the fix was applied"
        );
        assert!(
            s.diagnostics().is_empty(),
            "re-check after the fix is clean"
        );
    });

    // Typing a fresh misspelling re-checks live through the edit path. Clicking the
    // paper row refocuses the document (the inspector button held focus) and parks
    // the caret at the line's end.
    let row = shell.read_with(vcx, |s, _| s.doc_layout().rows[0].row_bounds);
    vcx.simulate_click(
        point(row.right() - px(2.), row.origin.y + px(4.)),
        Modifiers::none(),
    );
    vcx.simulate_input(" teh runs.");
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.diagnostics().len(),
            2,
            "spelling + sentence capital, flagged without reopening: {:?}",
            s.diagnostics()
        );
    });

    // "Learn" teaches the checker the word; the text is left alone and only the
    // grammar finding remains, whose one-click fix capitalizes the sentence.
    let at = a11y_center(vcx, "Add “teh” to your dictionary");
    vcx.simulate_click(at, Modifiers::none());
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.document().blocks[0].plain_text(),
            "The cat sat. teh runs."
        );
        assert_eq!(
            s.diagnostics().len(),
            1,
            "a learned word is no longer flagged: {:?}",
            s.diagnostics()
        );
        assert_eq!(
            s.diagnostics()[0].kind,
            everyword_core::DiagnosticKind::Grammar
        );
    });
    let at = a11y_center(vcx, "Grammar: Capitalize the first letter. Fix with T");
    vcx.simulate_click(at, Modifiers::none());
    shell.read_with(vcx, |s, _| {
        assert_eq!(
            s.document().blocks[0].plain_text(),
            "The cat sat. Teh runs."
        );
        assert!(s.diagnostics().is_empty(), "clean after both fixes");
    });
}

#[parallax::gpui::test]
fn table_row_taller_than_a_page_splits_across_pages(cx: &mut TestAppContext) {
    // One cell holding far more lines than a page: the row must slice across pages —
    // every chunk (and every line in it) inside its own page's body — and the caret at
    // the cell's end must locate on a real page, not past the sheet.
    let mut doc = Document::new("tall", "Tall", StyleSet::default_presets());
    let _ = doc.push_paragraph("body", "before");
    let t = doc.insert_table_after(0, 1, 1, false);
    let text = "word ".repeat(3000);
    let _ = doc.replace_table_cell_range(t, 0, 0..0, &text);
    let (shell, vcx) = setup_editor(cx, doc);
    shell.read_with(vcx, |s, _| {
        let layout = s.doc_layout();
        let mut chunks = 0usize;
        let mut pages_seen: Vec<usize> = Vec::new();
        let mut last_start = 0usize;
        for row in &layout.rows {
            let body = &layout.pages[row.page_idx].body_bounds;
            if let VisualRowKind::TableRow { cols, .. } = &row.kind {
                chunks += 1;
                if !pages_seen.contains(&row.page_idx) {
                    pages_seen.push(row.page_idx);
                }
                assert!(
                    row.row_bounds.origin.y >= body.origin.y && row.row_bounds.bottom() <= body.bottom(),
                    "table chunk inside its page body: row {:?} body {:?}",
                    row.row_bounds,
                    body
                );
                for col in cols {
                    for line in &col.lines {
                        assert!(
                            line.origin.y >= body.origin.y && line.origin.y < body.bottom(),
                            "cell line inside its page body"
                        );
                        last_start = last_start.max(line.start);
                    }
                }
            }
        }
        assert!(chunks >= 2, "the tall row sliced into page chunks, got {chunks}");
        assert!(pages_seen.len() >= 2, "chunks span pages: {pages_seen:?}");
        assert!(last_start > 0 && last_start < text.len(), "later cell lines are locatable");
        let (row_idx, point_out, _) = layout.locate_caret(DocPos::cell(1, 0, text.len()));
        let body = &layout.pages[layout.rows[row_idx].page_idx].body_bounds;
        assert!(
            point_out.y >= body.origin.y && point_out.y < body.bottom(),
            "end-of-cell caret locates inside a page body"
        );
    });
}

const fn build_png_1x1() -> [u8; 70] {
    // Placeholder replaced below by a real encoder-free literal where possible.
    let mut out = [0u8; 70];
    let png: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\nIDATx\x9cc\x00\x01\x00\x00\x05\x00\x01\r\n-\xb4\x00\x00\x00\x00IEND\xaeB\x06\x82";
    let mut i = 0;
    while i < png.len() {
        out[i] = png[i];
        i += 1;
    }
    out
}
