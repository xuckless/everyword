//! Pure snapshot-based undo/redo history for `Document`, with typing coalescing.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::{DocPos, Document};

/// How an edit groups with the edits around it for undo.
///
/// Consecutive edits of one coalescing group (`Typing`, `Deleting`, or `Adjusting` a continuous
/// control such as a colour drag) form one undo step, like every Mac and Windows text editor; any
/// other edit, an undo/redo, or [`EditHistory::seal`] (caret moved, drag released) ends the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditGroup {
    Discrete,
    Typing,
    Deleting,
    Adjusting,
}

/// Bounded undo/redo stack for document edits. Serialised whole into the vault, so undo/redo
/// survive closing and reopening the app (the vault caps the file by `max_entries`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditHistory {
    /// Each snapshot carries the caret from before its edit (the run's first caret for a
    /// coalesced run), so undo/redo restore where the edit happened, not a clamped stale caret.
    undo_stack: VecDeque<(Document, Option<DocPos>)>,
    redo_stack: Vec<(Document, Option<DocPos>)>,
    max_entries: usize,
    /// Approximate serialized size of the retained snapshots: each one clones the whole document,
    /// image bytes included, so an entry count alone is not a safe bound.
    #[serde(default)]
    undo_bytes: usize,
    #[serde(default)]
    redo_bytes: usize,
    /// The coalescing run in progress; `Discrete` means none.
    open_run: EditGroup,
}

/// Rough total serialized size the stacks may hold. Text snapshots are tiny, so ordinary
/// documents keep every entry; a photo-heavy document keeps fewer instead of growing without
/// bound (in memory and in the history file).
const HISTORY_BUDGET_BYTES: usize = 8 * 1024 * 1024;

/// Cheap estimate of a document's serialized size: strings, payloads, and per-block/style
/// overhead. Image bytes count four times (JSON writes a byte as up to four digits and a comma).
fn document_estimate(doc: &Document) -> usize {
    fn text(s: &str) -> usize {
        s.len()
    }
    let blocks: usize = doc
        .blocks
        .iter()
        .map(|block| {
            let payload = match &block.kind {
                crate::BlockKind::Paragraph { runs, .. } => runs
                    .iter()
                    .map(|run| text(&run.text) + run.format.font_family.as_ref().map_or(0, |f| text(f)))
                    .sum(),
                crate::BlockKind::Code(code) => text(&code.source) + text(&code.language),
                crate::BlockKind::Table(table) => {
                    table.cells.iter().flatten().map(|cell| text(cell)).sum()
                }
                crate::BlockKind::Image(image) => {
                    text(&image.asset_id)
                        + text(&image.alt_text)
                        + text(&image.asset_format)
                        + image.asset_bytes.len() * 4
                }
                crate::BlockKind::Checklist(list) => list.items.iter().map(|item| text(&item.text)).sum(),
                crate::BlockKind::Math(math) => text(&math.source),
                crate::BlockKind::Divider | crate::BlockKind::TableOfContents(_) => 0,
            };
            payload + 128
        })
        .sum();
    blocks + text(&doc.title) + doc.tags.iter().map(|t| text(t)).sum::<usize>() + doc.styles.iter().count() * 256
}

impl EditHistory {
    pub fn new(max_entries: usize) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            max_entries: max_entries.max(1),
            undo_bytes: 0,
            redo_bytes: 0,
            open_run: EditGroup::Discrete,
        }
    }

    /// Records the state *before* an edit and clears any redo branch. An edit that continues the
    /// open run of the same group adds no step: the run's first snapshot already restores it.
    pub fn record(&mut self, before: Document, group: EditGroup) {
        self.record_with_caret(before, group, None);
    }

    /// [`Self::record`] with the caret from before the edit, restored by the matching undo.
    pub fn record_with_caret(&mut self, before: Document, group: EditGroup, caret: Option<DocPos>) {
        // A record whose `before` already tops the stack is a no-op record (the edit in between
        // changed nothing, or returned to the snapshot): it adds no step and, crucially, leaves
        // the open run untouched, so Typing → no-op → Typing still coalesces into one step.
        if self.undo_stack.back().is_some_and(|(doc, _)| doc == &before) {
            return;
        }
        self.remeasure_legacy_totals();
        let continues_run = group != EditGroup::Discrete && group == self.open_run;
        self.open_run = group;
        self.redo_stack.clear();
        self.redo_bytes = 0;
        if continues_run {
            return;
        }
        if self.undo_stack.len() >= self.max_entries
            && let Some((dropped, _)) = self.undo_stack.pop_front()
        {
            self.undo_bytes = self.undo_bytes.saturating_sub(document_estimate(&dropped));
        }
        self.undo_bytes = self.undo_bytes.saturating_add(document_estimate(&before));
        self.undo_stack.push_back((before, caret));
        // An image-heavy snapshot can be most of the budget on its own; always keep the newest.
        while self.undo_bytes > HISTORY_BUDGET_BYTES && self.undo_stack.len() > 1 {
            if let Some((dropped, _)) = self.undo_stack.pop_front() {
                self.undo_bytes = self.undo_bytes.saturating_sub(document_estimate(&dropped));
            }
        }
    }

    /// A history loaded from before size accounting existed has zero totals over non-empty
    /// stacks: measure them once, whichever entry point (record/undo/redo) comes first —
    /// a redo first would otherwise leave undo_bytes permanently undercounted.
    fn remeasure_legacy_totals(&mut self) {
        if self.undo_bytes == 0 && !self.undo_stack.is_empty() {
            self.undo_bytes = self.undo_stack.iter().map(|(doc, _)| document_estimate(doc)).sum();
        }
        if self.redo_bytes == 0 && !self.redo_stack.is_empty() {
            self.redo_bytes = self.redo_stack.iter().map(|(doc, _)| document_estimate(doc)).sum();
        }
    }

    /// Ends the open typing/deleting run, so the next edit starts a new undo step.
    pub fn seal(&mut self) {
        self.open_run = EditGroup::Discrete;
    }

    pub fn undo(&mut self, current: Document) -> Option<Document> {
        self.undo_with_caret(current, None).map(|(doc, _)| doc)
    }

    pub fn redo(&mut self, current: Document) -> Option<Document> {
        self.redo_with_caret(current, None).map(|(doc, _)| doc)
    }

    /// [`Self::undo`] keeping the current caret for the matching redo, and returning the restored
    /// snapshot's caret (where the undone edit had begun).
    pub fn undo_with_caret(
        &mut self,
        current: Document,
        caret: Option<DocPos>,
    ) -> Option<(Document, Option<DocPos>)> {
        self.remeasure_legacy_totals();
        self.seal();
        let prev = self.undo_stack.pop_back()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(document_estimate(&prev.0));
        self.redo_bytes = self.redo_bytes.saturating_add(document_estimate(&current));
        self.redo_stack.push((current, caret));
        Some(prev)
    }

    /// [`Self::redo`] keeping the current caret for the matching undo, and returning the restored
    /// snapshot's caret (where the redone edit had begun).
    pub fn redo_with_caret(
        &mut self,
        current: Document,
        caret: Option<DocPos>,
    ) -> Option<(Document, Option<DocPos>)> {
        self.remeasure_legacy_totals();
        self.seal();
        let next = self.redo_stack.pop()?;
        self.redo_bytes = self.redo_bytes.saturating_sub(document_estimate(&next.0));
        self.undo_bytes = self.undo_bytes.saturating_add(document_estimate(&current));
        self.undo_stack.push_back((current, caret));
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// How many undo steps are retained right now.
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StyleSet;

    fn doc_with(text: &str) -> Document {
        let mut d = Document::new("h", "History", StyleSet::default_presets());
        let _ = d.push_paragraph("body", text);
        d
    }

    #[test]
    fn undo_redo_lifecycle() {
        let mut history = EditHistory::new(3);
        let d0 = doc_with("v0");
        let d1 = doc_with("v1");
        let d2 = doc_with("v2");

        assert!(!history.can_undo());
        assert!(!history.can_redo());

        history.record(d0.clone(), EditGroup::Discrete);
        history.record(d1.clone(), EditGroup::Discrete);
        assert!(history.can_undo());

        assert_eq!(history.undo(d2.clone()), Some(d1.clone()));
        assert!(history.can_redo());
        assert_eq!(history.undo(d1.clone()), Some(d0.clone()));
        assert!(!history.can_undo());
        assert_eq!(history.undo(d0.clone()), None);

        assert_eq!(history.redo(d0.clone()), Some(d1.clone()));

        // New edit clears redo stack
        history.record(d1.clone(), EditGroup::Discrete);
        assert!(!history.can_redo());
    }

    /// Each row records `steps` in order, then counts how many undos are available.
    #[test]
    fn coalescing_table() {
        use EditGroup::{Adjusting as A, Deleting as D, Discrete as X, Typing as T};
        let cases: [(&str, &[Option<EditGroup>], usize); 10] = [
            ("one colour drag is one step", &[Some(A), Some(A), Some(A), None], 1),
            ("two drags are two steps", &[Some(A), None, Some(A)], 2),
            ("one typing run is one step", &[Some(T), Some(T), Some(T)], 1),
            ("discrete edits never coalesce", &[Some(X), Some(X)], 2),
            ("typing then deleting are two runs", &[Some(T), Some(T), Some(D), Some(D)], 2),
            ("seal splits a typing run", &[Some(T), None, Some(T)], 2),
            ("discrete edit interrupts typing", &[Some(T), Some(X), Some(T)], 3),
            ("deleting run is one step", &[Some(D), Some(D)], 1),
            ("bounded to max entries", &[Some(X), Some(X), Some(X), Some(X), Some(X)], 4),
            ("empty history", &[], 0),
        ];
        for (name, steps, expected) in cases {
            let mut history = EditHistory::new(4);
            for (i, step) in steps.iter().enumerate() {
                match step {
                    Some(group) => history.record(doc_with(&format!("s{i}")), *group),
                    None => history.seal(),
                }
            }
            let mut undos = 0;
            let mut current = doc_with("now");
            while let Some(prev) = history.undo(current) {
                undos += 1;
                current = prev;
            }
            assert_eq!(undos, expected, "case: {name}");
        }
    }

    #[test]
    fn noop_record_does_not_split_a_run_and_carets_round_trip() {
        use crate::DocPos;
        let mut history = EditHistory::new(10);
        let s0 = doc_with("s0");
        history.record_with_caret(s0.clone(), EditGroup::Typing, Some(DocPos::at(0, 2)));
        // A no-op record (before == stack top) between two typing records: still one run.
        history.record(s0.clone(), EditGroup::Adjusting);
        history.record_with_caret(doc_with("s1"), EditGroup::Typing, Some(DocPos::at(0, 5)));
        let undone = history.undo_with_caret(doc_with("s2"), Some(DocPos::at(0, 9)));
        assert_eq!(undone, Some((s0.clone(), Some(DocPos::at(0, 2)))), "one step, caret from before the run");
        let (doc, caret) = undone.unwrap_or((doc_with("s2"), None));
        let redone = history.redo_with_caret(doc, caret);
        assert_eq!(redone, Some((doc_with("s2"), Some(DocPos::at(0, 9)))), "caret from before the undo");
    }

    #[test]
    fn history_keeps_text_depth_but_bounds_image_heavy_snapshots() {
        // Text-only snapshots are tiny: the entry cap is what binds.
        let mut text = EditHistory::new(120);
        for i in 0..100 {
            text.record(doc_with(&format!("text {i}")), EditGroup::Discrete);
        }
        assert_eq!(text.undo_depth(), 100);

        // Each snapshot of a document holding a 2 MiB photo costs about the whole size budget on
        // its own (JSON counts a byte as up to four digits), so only the newest is kept.
        let photo = || {
            let mut d = Document::new("photo", "Photo", StyleSet::default_presets());
            let _ = d.push_paragraph("body", "caption");
            d.insert_image_after(0, crate::ImageBlock {
                asset_id: "p.png".into(),
                alt_text: "photo".into(),
                intrinsic: crate::ImageDimensions { width_px: 10, height_px: 10 },
                display_width_pt: 10.0,
                display_height_pt: 10.0,
                visual: Default::default(),
                align: Default::default(),
                crop: Default::default(),
                page_break_before: false,
                asset_bytes: vec![7; 2 * 1024 * 1024],
                asset_format: "png".into(),
            });
            d
        };
        let mut images = EditHistory::new(120);
        for i in 0..8 {
            let mut snapshot = photo();
            snapshot.title = format!("photo {i}");
            images.record(snapshot, EditGroup::Discrete);
        }
        assert!(images.undo_depth() >= 1, "the newest step is always kept");
        assert!(images.undo_depth() <= 2, "image snapshots stay within the size budget: {}", images.undo_depth());
    }

    #[test]
    fn legacy_stack_remeasures_on_the_redo_path() {
        // A history file saved before size accounting existed loads with zero totals but
        // non-empty stacks. The lazy re-measure lived only in record(), so a redo first
        // permanently undercounted undo_bytes and the size budget stopped binding.
        let mut history = EditHistory::new(10);
        let d0 = doc_with("s0");
        let d1 = doc_with("s1");
        let d2 = doc_with("s2");
        history.record(d0.clone(), EditGroup::Discrete);
        history.record(d1.clone(), EditGroup::Discrete);
        assert_eq!(history.undo(d2.clone()), Some(d1.clone()));
        history.undo_bytes = 0;
        history.redo_bytes = 0;
        assert_eq!(history.redo(d0.clone()), Some(d2.clone()));
        assert_eq!(
            history.undo_bytes,
            document_estimate(&d0) + document_estimate(&d1),
            "redo re-measures the pre-existing undo stack, not just the redone current"
        );
    }

    #[test]
    fn typing_run_undoes_to_state_before_the_run() {
        let mut history = EditHistory::new(10);
        history.record(doc_with(""), EditGroup::Typing);
        history.record(doc_with("h"), EditGroup::Typing);
        history.record(doc_with("he"), EditGroup::Typing);
        assert_eq!(history.undo(doc_with("hey")), Some(doc_with("")));
        // After undo the run is sealed: typing again starts a fresh step.
        history.record(doc_with(""), EditGroup::Typing);
        assert_eq!(history.undo(doc_with("x")), Some(doc_with("")));
    }
}
