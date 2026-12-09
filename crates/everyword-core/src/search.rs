//! Pure Find & Replace over every editable text unit: paragraphs, code blocks, table cells,
//! and figure captions.

use crate::document::{BlockKind, DocPos, Document};

/// The Find & Replace options (Apple Pages' "Match Case" and "Whole Words").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub match_case: bool,
    pub whole_words: bool,
}

/// One hit, as a `[start..end)` range inside a single text unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindMatch {
    pub start: DocPos,
    pub end: DocPos,
}

/// Every non-overlapping occurrence of `query`, in document order.
pub fn find_all(doc: &Document, query: &str, options: FindOptions) -> Vec<FindMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (block_idx, block) in doc.blocks.iter().enumerate() {
        let cells = match &block.kind {
            BlockKind::Table(table) => table.cell_count(),
            BlockKind::Divider => 0,
            _ => 1,
        };
        for cell_idx in 0..cells {
            let text = block.cell_text(cell_idx);
            out.extend(find_in_text(&text, query, options).into_iter().map(|range| FindMatch {
                start: DocPos::cell(block_idx, cell_idx, range.start),
                end: DocPos::cell(block_idx, cell_idx, range.end),
            }));
        }
    }
    out
}

/// Replaces every match with `replacement` and returns how many were replaced. Replaced text
/// inherits the formatting at the start of its match.
pub fn replace_all(
    doc: &mut Document,
    query: &str,
    replacement: &str,
    options: FindOptions,
) -> usize {
    let matches = find_all(doc, query, options);
    // Back to front, so earlier offsets stay valid while later text changes length.
    for m in matches.iter().rev() {
        replace_match(doc, *m, replacement);
    }
    matches.len()
}

/// Replaces one match and returns the caret position just after the inserted text.
pub fn replace_match(doc: &mut Document, m: FindMatch, replacement: &str) -> DocPos {
    let Some(block) = doc.blocks.get(m.start.block_idx) else {
        return m.start;
    };
    let id = block.id;
    let range = m.start.offset..m.end.offset;
    let caret = match block.kind {
        BlockKind::Table(_) => doc.replace_table_cell_range(id, m.start.cell_idx, range, replacement),
        _ => doc.replace_range(id, range, replacement),
    };
    DocPos::cell(m.start.block_idx, m.start.cell_idx, caret.unwrap_or(m.start.offset))
}

fn find_in_text(text: &str, query: &str, options: FindOptions) -> Vec<std::ops::Range<usize>> {
    let fold = |c: char| -> char {
        if options.match_case {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let needle: Vec<char> = query.chars().map(fold).collect();
    let hay: Vec<(usize, char)> = text.char_indices().collect();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let hit = hay[i..i + needle.len()]
            .iter()
            .zip(&needle)
            .all(|(&(_, h), &n)| fold(h) == n);
        let end_i = i + needle.len();
        let bounded = !options.whole_words
            || (i.checked_sub(1).is_none_or(|p| !is_word(hay[p].1))
                && hay.get(end_i).is_none_or(|&(_, c)| !is_word(c)));
        if hit && bounded {
            let end = hay.get(end_i).map_or(text.len(), |&(b, _)| b);
            out.push(hay[i].0..end);
            i = end_i;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StyleSet;

    fn doc() -> Document {
        let mut d = Document::new("s", "Search", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "The cat sat. Cat café, concatenate CAT.");
        let _ = d.push_code_block("rust", "let cat = 1;\ncat += 1;", false);
        let t = d.insert_table_after(1, 1, 2, false);
        let _ = d.replace_table_cell_range(t, 1, 0..0, "a cat cell");
        d
    }

    #[test]
    fn find_all_cases() {
        let both = FindOptions {
            match_case: true,
            whole_words: true,
        };
        // (name, query, options, expected (block, cell, start, end) per match)
        type Case<'a> = (&'a str, &'a str, FindOptions, Vec<(usize, usize, usize, usize)>);
        let cases: [Case; 7] = [
            ("empty query finds nothing", "", FindOptions::default(), vec![]),
            (
                "case-insensitive substring spans paragraph, code and table cell",
                "cat",
                FindOptions::default(),
                vec![
                    (0, 0, 4, 7),
                    (0, 0, 13, 16),
                    (0, 0, 27, 30),
                    (0, 0, 36, 39),
                    (1, 0, 4, 7),
                    (1, 0, 13, 16),
                    (2, 1, 2, 5),
                ],
            ),
            (
                "match case keeps only exact casing",
                "Cat",
                FindOptions {
                    match_case: true,
                    whole_words: false,
                },
                vec![(0, 0, 13, 16)],
            ),
            (
                "whole words skips 'concatenate'",
                "cat",
                FindOptions {
                    match_case: false,
                    whole_words: true,
                },
                vec![
                    (0, 0, 4, 7),
                    (0, 0, 13, 16),
                    (0, 0, 36, 39),
                    (1, 0, 4, 7),
                    (1, 0, 13, 16),
                    (2, 1, 2, 5),
                ],
            ),
            ("both options", "CAT", both, vec![(0, 0, 36, 39)]),
            (
                "non-ASCII query uses byte offsets",
                "CAFÉ",
                FindOptions::default(),
                vec![(0, 0, 17, 22)],
            ),
            ("absent text", "dog", FindOptions::default(), vec![]),
        ];
        let d = doc();
        for (name, query, options, expected) in cases {
            let got: Vec<_> = find_all(&d, query, options)
                .into_iter()
                .map(|m| (m.start.block_idx, m.start.cell_idx, m.start.offset, m.end.offset))
                .collect();
            assert_eq!(got, expected, "case: {name}");
        }
    }

    #[test]
    fn replace_all_rewrites_every_unit_and_counts() {
        let mut d = doc();
        let n = replace_all(
            &mut d,
            "cat",
            "dog",
            FindOptions {
                match_case: false,
                whole_words: true,
            },
        );
        assert_eq!(n, 6);
        assert_eq!(d.blocks[0].plain_text(), "The dog sat. dog café, concatenate dog.");
        assert_eq!(d.blocks[1].plain_text(), "let dog = 1;\ndog += 1;");
        assert_eq!(d.blocks[2].cell_text(1), "a dog cell");
        assert!(find_all(&d, "cat", FindOptions { match_case: false, whole_words: true }).is_empty());
    }

    #[test]
    fn replace_match_returns_caret_after_replacement() {
        let mut d = doc();
        let first = find_all(&d, "sat", FindOptions::default())[0];
        let caret = replace_match(&mut d, first, "lounged");
        assert_eq!(caret, DocPos::at(0, 15));
        assert!(d.blocks[0].plain_text().starts_with("The cat lounged."));
    }
}
