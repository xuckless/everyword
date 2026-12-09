//! Pure snapshot-based undo/redo history for `Document`, with typing coalescing.

use std::collections::VecDeque;

use crate::Document;

/// How an edit groups with the edits around it for undo.
///
/// Consecutive edits of one coalescing group (`Typing`, `Deleting`, or `Adjusting` a continuous
/// control such as a colour drag) form one undo step, like every Mac and Windows text editor; any
/// other edit, an undo/redo, or [`EditHistory::seal`] (caret moved, drag released) ends the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditGroup {
    Discrete,
    Typing,
    Deleting,
    Adjusting,
}

/// Bounded undo/redo stack for document edits.
#[derive(Debug, Clone)]
pub struct EditHistory {
    undo_stack: VecDeque<Document>,
    redo_stack: Vec<Document>,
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
        let continues_run = group != EditGroup::Discrete && group == self.open_run;
        self.open_run = group;
        self.redo_stack.clear();
        if continues_run || self.undo_stack.back() == Some(&before) {
            return;
        }
        if self.undo_stack.len() >= self.max_entries {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(before);
    }

    /// Ends the open typing/deleting run, so the next edit starts a new undo step.
    pub fn seal(&mut self) {
        self.open_run = EditGroup::Discrete;
    }

    pub fn undo(&mut self, current: Document) -> Option<Document> {
        self.seal();
        let prev = self.undo_stack.pop_back()?;
        self.redo_stack.push(current);
        Some(prev)
    }

    pub fn redo(&mut self, current: Document) -> Option<Document> {
        self.seal();
        let next = self.redo_stack.pop()?;
        self.undo_stack.push_back(current);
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
