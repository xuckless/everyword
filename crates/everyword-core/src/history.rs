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
    /// The coalescing run in progress; `Discrete` means none.
    open_run: EditGroup,
}

impl EditHistory {
    pub fn new(max_entries: usize) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            max_entries: max_entries.max(1),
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
        let continues_run = group != EditGroup::Discrete && group == self.open_run;
        self.open_run = group;
        self.redo_stack.clear();
        if continues_run {
            return;
        }
        if self.undo_stack.len() >= self.max_entries {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back((before, caret));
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
        self.seal();
        let prev = self.undo_stack.pop_back()?;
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
        self.seal();
        let next = self.redo_stack.pop()?;
        self.undo_stack.push_back((current, caret));
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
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
