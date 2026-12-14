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

/// Full case folding (Unicode CaseFolding.txt `F`/`C` mappings that `char::to_lowercase`
/// misses): `ß` folds to `ss`, ligatures to their letters, long s to `s`. Add a row here to
/// extend the fold; everything else goes through lowercase below.
const FULL_FOLDS: &[(char, &str)] = &[
    ('ß', "ss"),
    ('ſ', "s"),
    ('ﬀ', "ff"),
    ('ﬁ', "fi"),
    ('ﬂ', "fl"),
    ('ﬃ', "ffi"),
    ('ﬄ', "ffl"),
    ('ﬅ', "st"),
    ('ﬆ', "st"),
    ('ŉ', "\u{2bc}n"),
    ('ǰ', "j\u{30c}"),
];

fn fold_char(c: char, out: &mut Vec<char>, match_case: bool) {
    if match_case {
        out.push(c);
        return;
    }
    if let Some(&(_, folded)) = FULL_FOLDS.iter().find(|&&(ch, _)| ch == c) {
        out.extend(folded.chars());
        return;
    }
    for lc in c.to_lowercase() {
        // `ẞ` lowercases to `ß`, which itself folds to `ss`; `ς` folds to `σ`.
        let lc = if lc == 'ς' { 'σ' } else { lc };
        if let Some(&(_, folded)) = FULL_FOLDS.iter().find(|&&(ch, _)| ch == lc) {
            out.extend(folded.chars());
        } else {
            out.push(lc);
        }
    }
}

/// Full case folding of one char: every char of its lowercase mapping (`İ` folds to `i` plus a
/// combining dot, final sigma `ς` to `σ`), so a folded needle and haystack compare char for char
/// at full length instead of truncating each fold to its first char.
fn folded(chars: impl Iterator<Item = char>, match_case: bool) -> Vec<char> {
    let mut out = Vec::new();
    for c in chars {
        fold_char(c, &mut out, match_case);
    }
    out
}

fn find_in_text(text: &str, query: &str, options: FindOptions) -> Vec<std::ops::Range<usize>> {
    let needle = folded(query.chars(), options.match_case);
    if needle.is_empty() {
        return Vec::new();
    }
    // Folded haystack chars with the byte span of the original char each came from. A char
    // that folds to several chars (`İ` -> `i` + combining dot) repeats its span, so a match
    // ending mid-fold still covers the whole source char — never an empty range inside it.
    let mut hay: Vec<char> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    let mut firsts: Vec<bool> = Vec::new();
    for (byte, ch) in text.char_indices() {
        let mut f = Vec::new();
        fold_char(ch, &mut f, options.match_case);
        for (n, fc) in f.into_iter().enumerate() {
            hay.push(fc);
            starts.push(byte);
            ends.push(byte + ch.len_utf8());
            firsts.push(n == 0);
        }
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    // A word boundary is required only beside a word char of the query itself: searching for
    // "cat." must match in "cat.x" (the '.' needs no boundary), and ".cat" likewise before it.
    let left_needs = needle.first().is_some_and(|c| is_word(*c));
    let right_needs = needle.last().is_some_and(|c| is_word(*c));
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let hit = hay[i..i + needle.len()] == needle[..];
        let end_i = i + needle.len();
        let bounded = !options.whole_words
            || ((!left_needs || i.checked_sub(1).is_none_or(|p| !is_word(hay[p])))
                && (!right_needs || hay.get(end_i).is_none_or(|c| !is_word(*c))));
        // A match must start at a source char's first folded char: querying the combining dot
        // of `İ` alone must not match half a character. (Ending mid-fold is fine — the range
        // extends to the whole source char below.)
        if hit && bounded && firsts[i] {
            let end = ends[end_i - 1];
            out.push(starts[i]..end);
            // Skip every folded char of the source chars this match consumed, so the second
            // `s` of `ß` cannot match again as a separate hit.
            i = end_i;
            while i < hay.len() && starts[i] < end {
                i += 1;
            }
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
    fn folding_is_full_length_and_whole_word_edges_follow_the_query() {
        let mut d = Document::new("s", "S", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "i İ i\u{307} plain Σς cat.x");
        let ci = FindOptions::default();
        let hits = |q: &str, o: FindOptions| {
            find_all(&d, q, o)
                .iter()
                .map(|m| (m.start.offset, m.end.offset))
                .collect::<Vec<_>>()
        };
        // `İ` folds to `i` + combining dot: it matches the two-char sequence only, and the full
        // byte range, never the bare ASCII `i` or a partial range.
        assert_eq!(hits("İ", ci), vec![(2, 4), (5, 8)], "İ full fold");
        // Σ folds to σ and final sigma ς folds to σ too: both match, whole ranges.
        assert_eq!(hits("Σ", ci), vec![(15, 17), (17, 19)], "sigma fold");
        // Whole words beside punctuation: the query's '.' edge needs no boundary after it.
        let ww = FindOptions { match_case: false, whole_words: true };
        assert_eq!(hits("cat.", ww), vec![(20, 24)], "punctuation edge");
        assert_eq!(hits("cat", ww), vec![(20, 23)], "the dot is a word boundary for a word query");
    }

    #[test]
    fn partial_fold_matches_cover_the_whole_source_char() {
        let mut d = Document::new("s", "S", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "İ straße ﬀ STRASSE");
        let ci = FindOptions::default();
        let hits = |q: &str| {
            find_all(&d, q, ci)
                .iter()
                .map(|m| (m.start.offset, m.end.offset))
                .collect::<Vec<_>>()
        };
        // `i` matches only the first folded char of `İ`; the range still covers all of `İ`,
        // never the empty (0, 0) that made replace-all insert beside it instead.
        assert_eq!(hits("i"), vec![(0, 2)], "partial fold of İ");
        assert_eq!(hits("\u{307}"), vec![], "the combining dot alone is half a character, never a match");
        // Full folding: `ß` is `ss`, the ligature `ﬀ` is `ff` — both directions.
        assert_eq!(hits("strasse"), vec![(3, 10), (15, 22)], "ß/ss fold");
        assert_eq!(hits("straße"), vec![(3, 10), (15, 22)], "ss/ß fold");
        assert_eq!(hits("ff"), vec![(11, 14)], "ligature fold");
        assert_eq!(hits("s"), vec![(3, 4), (7, 9), (15, 16), (19, 20), (20, 21)], "one hit per s, ß counts once");
        // And replace-all actually replaces the folded char instead of inserting beside it.
        assert_eq!(replace_all(&mut d, "i", "X", ci), 1);
        assert!(d.blocks[0].plain_text().starts_with("X straße"), "got {:?}", d.blocks[0].plain_text());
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
