//! Deterministic randomized editing over every block kind: no operation may panic, every
//! intermediate document must stay structurally valid, every caret must stay inside a text unit
//! on a char boundary, and undo/redo must reproduce the exact snapshots in both directions.
//!
//! The generator is a fixed-seed LCG (no dependency, no wall clock), so a failure replays exactly.

use everyword_core::{
    BlockKind, DeleteUnit, DocPos, Document, EditGroup, EditHistory, FormatFlag, ImageBlock,
    ImageDimensions, ListKind, StyleId, StyleSet,
};

/// A small deterministic pseudo-random source.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    fn pick(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() as usize) % n }
    }
}

fn doc() -> Document {
    let mut d = Document::new("fuzz", "Invariants", StyleSet::assignment_qa_preset());
    let _ = d.push_paragraph("title", "Structured text ünïcode 😀");
    let _ = d.push_paragraph("question", "Why does a caret stay inside its unit?");
    let _ = d.push_paragraph("answer", "Because every edit clamps to a char boundary.");
    let _ = d.push_code_block("rust", "fn add(a: u32, b: u32) -> u32 {\n    a + b\n}", true);
    d.insert_table_after(2, 3, 3, true);
    let _ = d.replace_table_cell_range(d.blocks[3].id, 4, 0..0, "a😀b");
    let _ = d.push_paragraph("body", "tail paragraph");
    d.insert_checklist_after(4, vec![
        everyword_core::ChecklistItem::new("first", false),
        everyword_core::ChecklistItem::new("done", true),
    ]);
    d.insert_math_after(5, "e = mc^2", true);
    d.insert_divider_after(6);
    d.insert_image_after(7, ImageBlock {
        asset_id: "fig".into(),
        alt_text: "caption".into(),
        intrinsic: ImageDimensions { width_px: 80, height_px: 40 },
        display_width_pt: 80.0,
        display_height_pt: 40.0,
        visual: Default::default(),
        align: Default::default(),
        crop: Default::default(),
        page_break_before: false,
        asset_bytes: Vec::new(),
        asset_format: String::new(),
    });
    d
}

fn unit_text(doc: &Document, idx: usize, cell: usize) -> String {
    doc.blocks
        .get(idx)
        .map(|block| block.cell_text(cell.min(block.cell_text_count().saturating_sub(1))))
        .unwrap_or_default()
}

/// Clamps any position into the document, a real cell, and a char boundary.
fn clamp(doc: &Document, mut pos: DocPos) -> DocPos {
    let Some(last) = doc.blocks.len().checked_sub(1) else {
        return DocPos::default();
    };
    pos.block_idx = pos.block_idx.min(last);
    let count = doc.blocks[pos.block_idx].cell_text_count().max(1);
    pos.cell_idx = pos.cell_idx.min(count - 1);
    let text = unit_text(doc, pos.block_idx, pos.cell_idx);
    pos.offset = text.floor_char_boundary(pos.offset.min(text.len()));
    pos
}

fn random_pos(rng: &mut Lcg, doc: &Document) -> DocPos {
    let block = rng.pick(doc.blocks.len());
    let cells = doc.blocks[block].cell_text_count().max(1);
    let cell = rng.pick(cells);
    let len = unit_text(doc, block, cell).len();
    clamp(doc, DocPos::cell(block, cell, rng.pick(len + 1)))
}

/// Asserts the invariants every edit path must preserve.
fn check(doc: &Document, caret: DocPos, step: usize) {
    assert!(doc.validate_for_editing().is_ok(), "step {step}: document invalid");
    assert!(caret.block_idx < doc.blocks.len(), "step {step}: caret block out of range");
    let count = doc.blocks[caret.block_idx].cell_text_count().max(1);
    assert!(caret.cell_idx < count, "step {step}: caret cell out of range");
    let text = unit_text(doc, caret.block_idx, caret.cell_idx);
    assert!(caret.offset <= text.len(), "step {step}: caret offset past text");
    assert!(text.is_char_boundary(caret.offset), "step {step}: caret not on a char boundary");
}

/// Runs one random edit; returns the new caret.
fn step(rng: &mut Lcg, doc: &mut Document, caret: DocPos) -> DocPos {
    let caret = clamp(doc, caret);
    let id = doc.blocks[caret.block_idx].id;
    match rng.pick(16) {
        0 => {
            let text = ["a", "é", "😀", " ", "\n", "word ", "x"][rng.pick(7)];
            doc.insert_plain_text(caret, text)
        }
        1 => doc.delete_backward(caret, caret, DeleteUnit::Char),
        2 => doc.delete_backward(caret, caret, DeleteUnit::Word),
        3 => doc.delete_forward(caret, caret, DeleteUnit::Char),
        4 => {
            let other = random_pos(rng, doc);
            doc.delete_doc_range(caret, other)
        }
        5 => {
            let _ = doc.split_block_at(id, caret.offset);
            DocPos::at(caret.block_idx, caret.offset)
        }
        6 => {
            let a = random_pos(rng, doc);
            let b = random_pos(rng, doc);
            doc.toggle_format_doc_range(a, b, FormatFlag::Bold);
            caret
        }
        7 => {
            let other = random_pos(rng, doc);
            let _ = doc.extract_doc_range(caret, other);
            caret
        }
        8 => {
            let _ = doc.merge_with_previous(id);
            caret
        }
        9 => {
            let kind = [ListKind::Bullet, ListKind::Decimal, ListKind::None, ListKind::LowerAlpha][rng.pick(4)];
            if let BlockKind::Paragraph { list_override, indent_level, .. } = &mut doc.blocks[caret.block_idx].kind {
                *list_override = Some(kind);
                *indent_level = rng.pick(4) as u8;
            }
            caret
        }
        10 => {
            let styles = ["body", "title", "heading-1", "question", "answer"];
            let _ = doc.set_block_style(id, StyleId::new(styles[rng.pick(styles.len())]));
            caret
        }
        11 => {
            let idx = caret.block_idx;
            let _ = doc.insert_table_after(idx, 1 + rng.pick(3), 1 + rng.pick(3), rng.pick(2) == 0);
            DocPos::cell((idx + 1).min(doc.blocks.len() - 1), 0, 0)
        }
        12 => {
            let idx = caret.block_idx;
            let _ = doc.insert_checklist_after(idx, vec![everyword_core::ChecklistItem::new("item", rng.pick(2) == 0)]);
            DocPos::at((idx + 1).min(doc.blocks.len() - 1), 0)
        }
        13 => {
            let idx = caret.block_idx;
            let _ = doc.insert_math_after(idx, "x + y", true);
            DocPos::at((idx + 1).min(doc.blocks.len() - 1), 0)
        }
        14 => {
            let _ = doc.insert_divider_after(caret.block_idx);
            DocPos::at((caret.block_idx + 1).min(doc.blocks.len() - 1), 0)
        }
        _ => {
            let items = match &doc.blocks[caret.block_idx].kind {
                BlockKind::Checklist(list) => list.items.len(),
                _ => 0,
            };
            let _ = doc.toggle_checklist_item(id, rng.pick(items.max(1)));
            caret
        }
    }
}

#[test]
fn randomized_edits_keep_the_document_valid_and_undoable() {
    for seed in [0x5EED_1234_ABCD_0001, 0x0BAD_F00D_0000_0002, 0xD00D_1234_5678_9ABC] {
        let mut rng = Lcg(seed);
        let mut doc = doc();
        let mut caret = DocPos::default();
        let mut history = EditHistory::new(10_000);
        // The document after every recorded change; state 0 is the starting document.
        let mut states: Vec<Document> = vec![doc.clone()];

        for step_idx in 0..300 {
            let before = doc.clone();
            let next = step(&mut rng, &mut doc, caret);
            caret = clamp(&doc, next);
            check(&doc, caret, step_idx);
            if doc != before {
                history.record_with_caret(before, EditGroup::Discrete, Some(caret));
                states.push(doc.clone());
            }
        }

        // Undo walks the recorded states back in exact reverse order, ending at the first.
        let mut current = doc.clone();
        let mut undone = 0usize;
        for expected in states.iter().rev().skip(1) {
            let Some((restored, _)) = history.undo_with_caret(current.clone(), None) else {
                break;
            };
            current = restored;
            undone += 1;
            assert_eq!(&current, expected, "seed {seed:#x}: undo restored an unexpected snapshot");
        }
        assert_eq!(undone, states.len() - 1, "seed {seed:#x}: every step is undoable");
        assert_eq!(current, states[0], "seed {seed:#x}: undoing everything restores the start");
        // And redo walks forward again to the final document.
        for expected in states.iter().skip(1) {
            let Some((restored, _)) = history.redo_with_caret(current.clone(), None) else {
                break;
            };
            current = restored;
            assert_eq!(&current, expected, "seed {seed:#x}: redo restored an unexpected snapshot");
        }
        assert_eq!(current, doc);
    }
}

#[test]
fn extract_and_delete_never_leave_a_half_slice() {
    let mut rng = Lcg(0xC0FF_EE00_1234_5678);
    for _ in 0..200 {
        let mut doc = doc();
        let a = random_pos(&mut rng, &doc);
        let b = random_pos(&mut rng, &doc);
        let text = doc.extract_doc_range(a, b);
        // The extracted text is plain UTF-8: slicing never panics, and deletion leaves a valid doc.
        let _ = text.chars().count();
        let deleted = doc.delete_doc_range(a, b);
        let caret = clamp(&doc, deleted);
        check(&doc, caret, 0);
    }
}
