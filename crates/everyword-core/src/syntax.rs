//! Pure, table-driven syntax token classifier for in-house `CodeBlock` highlighting.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxKind {
    Plain,
    Keyword,
    Type,
    String,
    Comment,
    Number,
}

impl SyntaxKind {
    ///Readable dark-on-light paper palette for code blocks.
    pub fn color_rgb(self) -> u32 {
        match self {
            Self::Plain => 0x1e293b,
            Self::Keyword => 0x7c3aed, // purple keyword
            Self::Type => 0x0f766e,    // teal type
            Self::String => 0xb45309,  // warm amber string
            Self::Comment => 0x64748b, // muted slate comment
            Self::Number => 0xbe123c,  // crimson literal
        }
    }
}

// Every recognized keyword across built-in languages is a static slice entry here.
const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "match", "if", "else", "for",
    "while", "loop", "return", "use", "mod", "const", "static", "async", "await", "where", "Self",
    "self", "true", "false", "def", "class", "import", "from", "function", "var", "module",
    "input", "output", "wire", "reg", "always", "assign", "begin", "end",
];

const TYPES: &[&str] = &[
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64", "bool",
    "str", "String", "Vec", "Option", "Result", "Box", "Arc", "Rc",
];

/// Classifies one line of source code into contiguous non-overlapping `(byte_range, SyntaxKind)` spans.
pub fn highlight_code_line(line: &str) -> Vec<(Range<usize>, SyntaxKind)> {
    if line.is_empty() {
        return Vec::new();
    }
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out: Vec<(Range<usize>, SyntaxKind)> = Vec::new();
    let mut i = 0usize;

    while i < len {
        // Line comment (`//` or `#`): only outside a string — a `#` inside quotes is text, not a
        // comment opener (the string arm below consumes quoted spans whole, `#` included).
        if (i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/') || bytes[i] == b'#' {
            push_span(&mut out, i..len, SyntaxKind::Comment);
            break;
        }
        // String or char literal (`"` or `'`, backslash-escaped): consumed whole so a comment
        // marker or keyword inside one is never classified separately.
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            push_span(&mut out, start..i, SyntaxKind::String);
            continue;
        }
        // Identifier / keyword / type
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            let kind = if KEYWORDS.contains(&word) {
                SyntaxKind::Keyword
            } else if TYPES.contains(&word) {
                SyntaxKind::Type
            } else {
                SyntaxKind::Plain
            };
            push_span(&mut out, start..i, kind);
            continue;
        }
        // Numeric literal
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                i += 1;
            }
            push_span(&mut out, start..i, SyntaxKind::Number);
            continue;
        }
        // Other UTF-8 character
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        push_span(&mut out, i..(i + ch_len), SyntaxKind::Plain);
        i += ch_len;
    }

    out
}

fn push_span(out: &mut Vec<(Range<usize>, SyntaxKind)>, range: Range<usize>, kind: SyntaxKind) {
    if let Some((last_r, last_k)) = out.last_mut()
        && *last_k == kind
        && last_r.end == range.start
    {
        last_r.end = range.end;
    } else {
        out.push((range, kind));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_keywords_types_strings_numbers_and_comments() {
        let line = "pub fn add(x: u32) -> u32 { 42 } // sum";
        let spans = highlight_code_line(line);
        let covered: usize = spans.iter().map(|(r, _)| r.len()).sum();
        assert_eq!(covered, line.len());
        assert!(spans.iter().any(|(r, k)| &line[r.clone()] == "pub" && *k == SyntaxKind::Keyword));
        assert!(spans.iter().any(|(r, k)| &line[r.clone()] == "u32" && *k == SyntaxKind::Type));
        assert!(spans.iter().any(|(r, k)| &line[r.clone()] == "42" && *k == SyntaxKind::Number));
        assert!(spans.iter().any(|(r, k)| &line[r.clone()] == "// sum" && *k == SyntaxKind::Comment));

        // A `#` inside a string is text, not a comment opener; char literals are strings too.
        let cases = [
            ("x = '# not a comment'", "'# not a comment'", SyntaxKind::String),
            ("let y = '#';", "'#'", SyntaxKind::String),
            ("let c = 'a'; // done", "'a'", SyntaxKind::String),
        ];
        for (src, needle, kind) in cases {
            let spans = highlight_code_line(src);
            assert_eq!(spans.iter().map(|(r, _)| r.len()).sum::<usize>(), src.len(), "{src}");
            assert!(
                spans.iter().any(|(r, k)| &src[r.clone()] == needle && *k == kind),
                "{src:?} missing {needle:?} as {kind:?}: {:?}",
                spans.iter().map(|(r, k)| (&src[r.clone()], k)).collect::<Vec<_>>()
            );
            assert!(
                !spans.iter().any(|(r, k)| *k == SyntaxKind::Comment && src[r.clone()].contains('#') && !src[r.clone()].starts_with("//")),
                "{src:?} misclassified a quoted # as comment"
            );
        }
    }
}
