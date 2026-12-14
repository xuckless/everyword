//! Pure keyboard-level edits (Backspace, Delete, paste) over a [`Document`], so the UI shell only
//! maps keys to these calls and places the returned caret.

use crate::document::{
    BlockKind, DocPos, Document, TableBlock, TextFormat, next_word_boundary, prev_word_boundary,
};

/// How much one Backspace/Delete press removes (`Alt`/`Ctrl` deletes a word).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteUnit {
    Char,
    Word,
}

impl DeleteUnit {
    fn before(self, text: &str, offset: usize) -> usize {
        match self {
            Self::Char => prev_char_boundary(text, offset),
            Self::Word => prev_word_boundary(text, offset),
        }
    }

    fn after(self, text: &str, offset: usize) -> usize {
        match self {
            Self::Char => next_char_boundary(text, offset),
            Self::Word => next_word_boundary(text, offset),
        }
    }
}

/// Byte offset of the character boundary before `idx` (0 at the start).
pub fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let clamped = s.floor_char_boundary(idx.min(s.len()));
    s[..clamped].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// Byte offset of the character boundary after `idx` (`s.len()` at the end).
pub fn next_char_boundary(s: &str, idx: usize) -> usize {
    let clamped = s.floor_char_boundary(idx.min(s.len()));
    s[clamped..]
        .chars()
        .next()
        .map_or(s.len(), |c| clamped + c.len_utf8())
}

impl Document {
    /// The caret position at the very end of block `idx` (last cell for tables).
    pub fn end_pos(&self, idx: usize) -> DocPos {
        match self.blocks.get(idx).map(|b| &b.kind) {
            Some(BlockKind::Table(table)) => {
                let last = table.cell_count().saturating_sub(1);
                DocPos::cell(idx, last, table.cell_text(last).len())
            }
            Some(_) => DocPos::at(idx, self.blocks[idx].plain_text().len()),
            None => DocPos::default(),
        }
    }

    /// Replaces `range` inside the text unit `pos` is in (a paragraph, code block, caption, or
    /// table cell), typing with `format` when given; returns the caret after the replacement.
    pub fn replace_in_unit(
        &mut self,
        pos: DocPos,
        range: std::ops::Range<usize>,
        text: &str,
        format: Option<TextFormat>,
    ) -> DocPos {
        let Some(block) = self.blocks.get(pos.block_idx) else {
            return pos;
        };
        let id = block.id;
        // A stale caret naming a phantom cell clamps to the last cell (the read paths
        // clamp the same way) and the returned caret names that real cell.
        let (cell_idx, caret) = match &block.kind {
            BlockKind::Table(table) => {
                let cell = pos.cell_idx.min(table.cell_count().saturating_sub(1));
                (cell, self.replace_table_cell_range(id, cell, range, text))
            }
            _ => (pos.cell_idx, self.replace_range_with_format(id, range, text, format)),
        };
        DocPos::cell(pos.block_idx, cell_idx, caret.unwrap_or(pos.offset))
    }

    /// Removes block `idx` (keeping at least one block) and returns the caret where it was.
    fn remove_block(&mut self, idx: usize) -> Option<DocPos> {
        if self.blocks.len() <= 1 || idx >= self.blocks.len() {
            return None;
        }
        self.blocks.remove(idx);
        Some(match idx {
            0 => DocPos::default(),
            _ => self.end_pos(idx - 1),
        })
    }

    /// One Backspace press over the selection `[a..b]` (collapsed when `a == b`).
    pub fn delete_backward(&mut self, a: DocPos, b: DocPos, unit: DeleteUnit) -> DocPos {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if start != end {
            return self.delete_doc_range(start, end);
        }
        let Some(block) = self.blocks.get(start.block_idx) else {
            return start;
        };
        let text = block.cell_text(start.cell_idx);
        match &block.kind {
            // An image's caption edits like any text: Backspace inside it erases a character (see
            // `delete_forward`, which already treats it so); only at caption offset 0 does the
            // `Image` arm below remove the figure.
            _ if start.offset > 0 => {
                let from = unit.before(&text, start.offset);
                self.replace_in_unit(start, from..start.offset, "", None)
            }
            BlockKind::Table(table) => {
                let empty = table.cells.iter().flatten().all(|c| c.trim().is_empty());
                match (start.cell_idx, empty) {
                    (0, true) => self.remove_block(start.block_idx).unwrap_or(start),
                    (0, false) => start,
                    (cell, _) => {
                        let prev = cell - 1;
                        DocPos::cell(start.block_idx, prev, table.cell_text(prev).len())
                    }
                }
            }
            BlockKind::Image(_) | BlockKind::Divider => {
                self.remove_block(start.block_idx).unwrap_or(start)
            }
            _ => {
                let id = block.id;
                match self.merge_with_previous(id) {
                    Ok(Some((res_id, offset))) => self
                        .blocks
                        .iter()
                        .position(|b| b.id == res_id)
                        .map_or(start, |idx| DocPos::at(idx, offset)),
                    // The previous block cannot join (table, image, sealed code): step
                    // the caret to its end instead of swallowing the keypress — the next
                    // Backspace then acts there (e.g. removes the figure).
                    _ => start
                        .block_idx
                        .checked_sub(1)
                        .filter(|prev| self.blocks.get(*prev).is_some())
                        .map_or(start, |prev| self.end_pos(prev)),
                }
            }
        }
    }

    /// One forward-Delete press over the selection `[a..b]` (collapsed when `a == b`).
    pub fn delete_forward(&mut self, a: DocPos, b: DocPos, unit: DeleteUnit) -> DocPos {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if start != end {
            return self.delete_doc_range(start, end);
        }
        let Some(block) = self.blocks.get(start.block_idx) else {
            return start;
        };
        let text = block.cell_text(start.cell_idx);
        if start.offset < text.len() {
            let to = unit.after(&text, start.offset);
            return self.replace_in_unit(start, start.offset..to, "", None);
        }
        if let BlockKind::Table(table) = &block.kind {
            // At a cell's end, forward-Delete steps into the next cell (mirroring
            // Backspace at a cell start stepping back); the last cell's end stays.
            let count = table.cell_count();
            let cell = start.cell_idx.min(count.saturating_sub(1));
            return if cell + 1 < count {
                DocPos::cell(start.block_idx, cell + 1, 0)
            } else {
                start
            };
        }
        let next = start.block_idx + 1;
        match self.blocks.get(next).map(|b| &b.kind) {
            Some(BlockKind::Image(_)) => {
                self.blocks.remove(next);
                start
            }
            Some(BlockKind::Table(_)) => DocPos::cell(next, 0, 0),
            Some(_) => match self.join_with_previous(next) {
                Some((_, offset)) => DocPos::at(start.block_idx, offset),
                // Sealed neighbour (non-empty code): step into it instead of dying.
                None => DocPos::at(next, 0),
            },
            None => start,
        }
    }

    /// Inserts multi-line plain text at `pos`: each newline starts a new paragraph, except inside
    /// code blocks and figure captions (kept verbatim) and table cells (flattened to one line).
    pub fn insert_plain_text(&mut self, pos: DocPos, text: &str) -> DocPos {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let Some(block) = self.blocks.get(pos.block_idx) else {
            return pos;
        };
        let at = pos.offset..pos.offset;
        match block.kind {
            BlockKind::Table(_) => self.replace_in_unit(pos, at, &text.replace('\n', " "), None),
            BlockKind::Code(_)
            | BlockKind::Image(_)
            | BlockKind::Checklist(_)
            | BlockKind::Math(_) => self.replace_in_unit(pos, at, &text, None),
            _ => {
                let mut caret = pos;
                // A caret on a Divider or a table of contents has no text to paste into:
                // writing there is a silent no-op that would swallow the first pasted line.
                // Start the new paragraph after it and paste there.
                if matches!(self.blocks[caret.block_idx].kind, BlockKind::Divider | BlockKind::TableOfContents(_))
                    && let Ok(new_id) = self.insert_next_block_after(self.blocks[caret.block_idx].id)
                    && let Some(idx) = self.blocks.iter().position(|b| b.id == new_id)
                {
                    caret = DocPos::at(idx, 0);
                }
                for (i, line) in text.split('\n').enumerate() {
                    if i > 0 {
                        let id = self.blocks[caret.block_idx].id;
                        // Follow the block `split_block_at` actually made: splitting an empty list
                        // item exits the list in place (same block), so advancing blindly would
                        // drop the line or write it into the next paragraph.
                        if let Ok(new_id) = self.split_block_at(id, caret.offset)
                            && let Some(idx) = self.blocks.iter().position(|b| b.id == new_id)
                        {
                            caret = DocPos::at(idx, 0);
                        }
                    }
                    let line_start = caret.offset;
                    caret = self.replace_in_unit(caret, caret.offset..caret.offset, line, None);
                    // Paste autoformat: URLs in the pasted line become real links.
                    let block_id = self.blocks[caret.block_idx].id;
                    self.linkify_block_range(block_id, line_start..caret.offset);
                }
                caret
            }
        }
    }

    /// Paste for external plain text: tab/newline-separated text landing in a table cell
    /// fills cells across and down (growing the table), exactly like Sheets/Excel TSV;
    /// everywhere else it is ordinary `insert_plain_text`.
    pub fn insert_paste_text(&mut self, pos: DocPos, text: &str) -> DocPos {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let Some(block) = self.blocks.get(pos.block_idx) else {
            return pos;
        };
        if !matches!(block.kind, BlockKind::Table(_))
            || (!normalized.contains('\t') && !normalized.contains('\n'))
        {
            return self.insert_plain_text(pos, &normalized);
        }
        let mut rows: Vec<Vec<String>> = normalized
            .split('\n')
            .map(|line| line.split('\t').map(str::to_string).collect())
            .collect();
        // A trailing newline terminates the last row; it does not add an empty one.
        if normalized.ends_with('\n') {
            rows.pop();
        }
        if rows.is_empty() || rows.iter().all(|r| r.iter().all(|c| c.is_empty())) {
            return self.insert_plain_text(pos, &normalized);
        }
        let col_count = rows.iter().map(Vec::len).max().unwrap_or(1);
        let mut grid = TableBlock::new(rows.len(), col_count, false);
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if let Some(slot) = grid.cell_text_mut(r * col_count + c) {
                    *slot = cell.clone();
                }
            }
        }
        self.fill_table_cells(pos, &grid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImageBlock, ImageDimensions, ListKind, StyleSet};

    fn doc() -> Document {
        let mut d = Document::new("e", "Edit", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "hello world");
        let _ = d.push_paragraph("body", "second line");
        d
    }

    #[test]
    fn char_boundaries_respect_utf8() {
        let s = "aé😀";
        let cases = [(0, 0, 1), (1, 0, 3), (3, 1, 7), (7, 3, 7), (99, 3, 7)];
        for (idx, prev, next) in cases {
            assert_eq!((prev_char_boundary(s, idx), next_char_boundary(s, idx)), (prev, next), "idx {idx}");
        }
    }

    #[test]
    fn backspace_and_delete_table() {
        type Op = fn(&mut Document) -> DocPos;
        // (name, operation, expected caret, expected texts of every block)
        let cases: [(&str, Op, DocPos, &[&str]); 9] = [
            (
                "backspace char",
                |d| d.delete_backward(DocPos::at(0, 5), DocPos::at(0, 5), DeleteUnit::Char),
                DocPos::at(0, 4),
                &["hell world", "second line"],
            ),
            (
                "backspace word",
                |d| d.delete_backward(DocPos::at(0, 11), DocPos::at(0, 11), DeleteUnit::Word),
                DocPos::at(0, 6),
                &["hello ", "second line"],
            ),
            (
                "backspace at start joins paragraphs",
                |d| d.delete_backward(DocPos::at(1, 0), DocPos::at(1, 0), DeleteUnit::Char),
                DocPos::at(0, 11),
                &["hello worldsecond line"],
            ),
            (
                "backspace at document start is a no-op",
                |d| d.delete_backward(DocPos::at(0, 0), DocPos::at(0, 0), DeleteUnit::Char),
                DocPos::at(0, 0),
                &["hello world", "second line"],
            ),
            (
                "backspace over a selection deletes it",
                |d| d.delete_backward(DocPos::at(1, 6), DocPos::at(0, 5), DeleteUnit::Word),
                DocPos::at(0, 5),
                &["hello line"],
            ),
            (
                "delete char",
                |d| d.delete_forward(DocPos::at(0, 0), DocPos::at(0, 0), DeleteUnit::Char),
                DocPos::at(0, 0),
                &["ello world", "second line"],
            ),
            (
                "delete word",
                |d| d.delete_forward(DocPos::at(1, 0), DocPos::at(1, 0), DeleteUnit::Word),
                DocPos::at(1, 0),
                &["hello world", " line"],
            ),
            (
                "delete at end joins next",
                |d| d.delete_forward(DocPos::at(0, 11), DocPos::at(0, 11), DeleteUnit::Char),
                DocPos::at(0, 11),
                &["hello worldsecond line"],
            ),
            (
                "delete at document end is a no-op",
                |d| d.delete_forward(DocPos::at(1, 11), DocPos::at(1, 11), DeleteUnit::Char),
                DocPos::at(1, 11),
                &["hello world", "second line"],
            ),
        ];
        for (name, op, caret, texts) in cases {
            let mut d = doc();
            assert_eq!(op(&mut d), caret, "caret: {name}");
            let got: Vec<String> = d.blocks.iter().map(|b| b.plain_text()).collect();
            assert_eq!(got, texts, "texts: {name}");
        }
    }

    #[test]
    fn delete_forward_joins_list_item_instead_of_outdenting_it() {
        let mut d = doc();
        if let BlockKind::Paragraph { list_override, indent_level, .. } = &mut d.blocks[1].kind {
            *list_override = Some(ListKind::Bullet);
            *indent_level = 1;
        }
        let caret = d.delete_forward(DocPos::at(0, 11), DocPos::at(0, 11), DeleteUnit::Char);
        assert_eq!(caret, DocPos::at(0, 11));
        assert_eq!(d.blocks.len(), 1);
    }

    #[test]
    fn rich_blocks_backspace_rules() {
        let mut d = doc();
        let figure = ImageBlock {
            asset_id: "f".into(),
            alt_text: "cap".into(),
            intrinsic: ImageDimensions { width_px: 10, height_px: 10 },
            display_width_pt: 10.0,
            display_height_pt: 10.0,
            visual: Default::default(),
            align: Default::default(),
            crop: Default::default(),
            page_break_before: false,
            asset_bytes: Vec::new(),
            asset_format: String::new(),
        };
        d.insert_image_after(0, figure);
        // Backspace inside the caption erases one caption character, like forward-Delete; the
        // figure itself goes only from caption offset 0.
        let caption_cases = [
            ("inside caption", DocPos::at(1, 3), DocPos::at(1, 2), 3usize, Some("ca")),
            ("caption start removes figure", DocPos::at(1, 0), DocPos::at(0, 11), 2, None),
        ];
        for (name, at, caret, blocks, caption) in caption_cases {
            let mut d = d.clone();
            assert_eq!(d.delete_backward(at, at, DeleteUnit::Char), caret, "{name}");
            assert_eq!(d.blocks.len(), blocks, "{name}");
            match caption {
                Some(text) => assert_eq!(d.blocks[1].plain_text(), text, "{name}"),
                None => assert!(d.blocks.iter().all(|b| !matches!(b.kind, BlockKind::Image(_))), "{name}"),
            }
        }

        let t = d.insert_table_after(0, 1, 2, false);
        let _ = d.replace_table_cell_range(t, 1, 0..0, "ab");
        let cases = [
            ("char inside cell", DocPos::cell(1, 1, 2), DocPos::cell(1, 1, 1), 4),
            ("cell start moves to previous cell", DocPos::cell(1, 1, 0), DocPos::cell(1, 0, 0), 4),
            ("first cell of non-empty table stays", DocPos::cell(1, 0, 0), DocPos::cell(1, 0, 0), 4),
        ];
        for (name, at, caret, blocks) in cases {
            assert_eq!(d.delete_backward(at, at, DeleteUnit::Char), caret, "{name}");
            assert_eq!(d.blocks.len(), blocks, "{name}");
        }
        let _ = d.replace_table_cell_range(t, 1, 0..1, "");
        assert_eq!(
            d.delete_backward(DocPos::cell(1, 0, 0), DocPos::cell(1, 0, 0), DeleteUnit::Char),
            DocPos::at(0, 11),
            "empty table is removed"
        );
        assert_eq!(d.blocks.len(), 3);

        // Boundary moves mirror each other: forward-Delete at a cell end steps into the
        // next cell (Backspace at a cell start steps back), and Backspace at the start of
        // the paragraph after a table steps into the table's last cell instead of dying.
        let mut d = doc();
        let t = d.insert_table_after(0, 1, 2, false);
        let _ = d.replace_table_cell_range(t, 0, 0..0, "ab");
        let _ = d.replace_table_cell_range(t, 1, 0..0, "cd");
        assert_eq!(
            d.delete_forward(DocPos::cell(1, 0, 2), DocPos::cell(1, 0, 2), DeleteUnit::Char),
            DocPos::cell(1, 1, 0),
            "forward delete at cell end moves to the next cell"
        );
        assert_eq!(
            d.delete_backward(DocPos::at(2, 0), DocPos::at(2, 0), DeleteUnit::Char),
            DocPos::cell(1, 1, 2),
            "backspace after a table steps into its last cell"
        );
        // Code blocks are sealed for joins, but the delete keys still move the caret
        // across the boundary instead of doing nothing.
        let mut d = doc();
        let _ = d.push_code_block("rust", "let x", false);
        assert_eq!(
            d.delete_backward(DocPos::at(2, 0), DocPos::at(2, 0), DeleteUnit::Char),
            DocPos::at(1, 11),
            "backspace at code start steps to the previous block's end"
        );
        assert_eq!(
            d.delete_forward(DocPos::at(1, 11), DocPos::at(1, 11), DeleteUnit::Char),
            DocPos::at(2, 0),
            "delete at paragraph end steps into the code block"
        );
    }

    #[test]
    fn paste_multiline_into_empty_list_item_and_divider() {
        // Pasting "\nhello" onto an empty bullet exits the list in place: the text must land in
        // that paragraph (not vanish, not land in the next one), in bounds.
        type Case = (&'static str, fn(&mut Document) -> DocPos, usize, &'static [&'static str]);
        let cases: [Case; 4] = [
            (
                "empty bullet is last block",
                |d| {
                    if let BlockKind::Paragraph { list_override, .. } = &mut d.blocks[1].kind {
                        *list_override = Some(ListKind::Bullet);
                    }
                    d.blocks.truncate(2);
                    d.blocks[1].kind = BlockKind::paragraph("");
                    if let BlockKind::Paragraph { list_override, .. } = &mut d.blocks[1].kind {
                        *list_override = Some(ListKind::Bullet);
                    }
                    d.insert_plain_text(DocPos::at(1, 0), "\nhello")
                },
                2,
                &["hello world", "hello"],
            ),
            (
                "empty bullet before a paragraph",
                |d| {
                    d.blocks[1].kind = BlockKind::paragraph("");
                    if let BlockKind::Paragraph { list_override, .. } = &mut d.blocks[1].kind {
                        *list_override = Some(ListKind::Bullet);
                    }
                    d.insert_plain_text(DocPos::at(1, 0), "\nhello")
                },
                2,
                &["hello world", "hello"],
            ),
            (
                "paste onto a divider starts a paragraph after it",
                |d| {
                    d.insert_divider_after(0);
                    d.insert_plain_text(DocPos::at(1, 0), "hello")
                },
                4,
                &["hello world", "", "hello", "second line"],
            ),
            (
                "paste onto a table of contents starts a paragraph after it",
                |d| {
                    d.insert_toc_after(0, crate::TocBlock::default());
                    d.insert_plain_text(DocPos::at(1, 0), "hello\nworld")
                },
                5,
                &["hello world", "", "hello", "world", "second line"],
            ),
        ];
        for (name, op, blocks, texts) in cases {
            let mut d = doc();
            let caret = op(&mut d);
            assert_eq!(d.blocks.len(), blocks, "{name}");
            let got: Vec<String> = d.blocks.iter().map(|b| b.plain_text()).collect();
            assert_eq!(got, texts, "{name}");
            assert!(caret.block_idx < d.blocks.len(), "{name}: caret in bounds");
        }
    }

    #[test]
    fn insert_plain_text_table() {
        let mut d = doc();
        let caret = d.insert_plain_text(DocPos::at(0, 5), ",\r\nnew\nlines");
        assert_eq!(caret, DocPos::at(2, 5));
        let got: Vec<String> = d.blocks.iter().map(|b| b.plain_text()).collect();
        assert_eq!(got, ["hello,", "new", "lines world", "second line"]);

        let _ = d.push_code_block("rust", "fn a() {}", false);
        let code_idx = d.blocks.len() - 1;
        let caret = d.insert_plain_text(DocPos::at(code_idx, 9), "\nfn b() {}\n");
        assert_eq!(caret, DocPos::at(code_idx, 20));
        assert_eq!(d.blocks.len(), code_idx + 1, "code paste never splits the block");
        assert_eq!(d.blocks[code_idx].plain_text(), "fn a() {}\nfn b() {}\n");

        d.insert_table_after(0, 1, 1, false);
        let caret = d.insert_plain_text(DocPos::cell(1, 0, 0), "a\nb");
        assert_eq!((caret, d.blocks[1].cell_text(0)), (DocPos::cell(1, 0, 3), "a b".to_string()));
    }
}
