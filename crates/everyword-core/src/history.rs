//! Pure snapshot-based undo/redo history for `Document`.

use crate::Document;

/// Bounded undo/redo stack for document edits.
#[derive(Debug, Clone)]
pub struct EditHistory {
    undo_stack: Vec<Document>,
    redo_stack: Vec<Document>,
    max_entries: usize,
}

impl EditHistory {
    pub fn new(max_entries: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_entries: max_entries.max(1),
        }
    }

    /// Records the state *before* an edit; clears any redo branch.
    pub fn record(&mut self, before: Document) {
        if self.undo_stack.last() == Some(&before) {
            return;
        }
        if self.undo_stack.len() >= self.max_entries {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(before);
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, current: Document) -> Option<Document> {
        let prev = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(prev)
    }

    pub fn redo(&mut self, current: Document) -> Option<Document> {
        let next = self.redo_stack.pop()?;
        self.undo_stack.push(current);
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

        history.record(d0.clone());
        history.record(d1.clone());
        assert!(history.can_undo());

        // Undo v2 -> v1 -> v0
        let cur = history.undo(d2.clone());
        assert_eq!(cur, Some(d1.clone()));
        assert!(history.can_redo());

        let cur = history.undo(d1.clone());
        assert_eq!(cur, Some(d0.clone()));
        assert!(!history.can_undo());

        // Redo v0 -> v1
        let cur = history.redo(d0.clone());
        assert_eq!(cur, Some(d1.clone()));

        // New edit clears redo stack
        history.record(d1.clone());
        assert!(!history.can_redo());
    }
}
