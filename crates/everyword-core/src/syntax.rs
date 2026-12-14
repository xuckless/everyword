//! Pure, table-driven syntax token classifier for in-house `CodeBlock` highlighting.
//!
//! Each language is one declarative row (names, keywords, types, comment openers); the
//! classifier walks a line once and reads the row. Unknown languages fall back to the shared
//! generic row, so a new language tag never renders unhighlighted.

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

/// One language row: the tags it answers to, its keyword/type tables, and comment openers.
struct LangSpec {
    names: &'static [&'static str],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    line_comments: &'static [&'static str],
    block_comment: bool,
    /// `'` opens a char literal (`'x'`), never a long string: a lifetime (`'a`) is plain.
    char_literal: bool,
}

const RUST: LangSpec = LangSpec {
    names: &["rust", "rs"],
    keywords: &[
        "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "match", "if", "else", "for",
        "while", "loop", "return", "use", "mod", "const", "static", "async", "await", "where",
        "Self", "self", "true", "false", "break", "continue", "in", "move", "ref", "dyn", "crate",
        "unsafe", "type", "as",
    ],
    types: &[
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "f32", "f64", "bool", "str", "String", "Vec", "Option", "Result", "Box", "Arc", "Rc",
    ],
    line_comments: &["//"],
    block_comment: true,
    char_literal: true,
};

const PYTHON: LangSpec = LangSpec {
    names: &["python", "py"],
    keywords: &[
        "def", "class", "import", "from", "return", "if", "elif", "else", "for", "while", "in",
        "not", "and", "or", "is", "None", "True", "False", "lambda", "with", "as", "pass", "break",
        "continue", "try", "except", "finally", "raise", "yield", "global", "print",
    ],
    types: &["int", "float", "str", "bool", "list", "dict", "set", "tuple", "bytes", "object"],
    line_comments: &["#"],
    block_comment: false,
    char_literal: false,
};

const JAVASCRIPT: LangSpec = LangSpec {
    names: &["javascript", "typescript", "js", "ts"],
    keywords: &[
        "function", "var", "let", "const", "return", "if", "else", "for", "while", "do", "switch",
        "case", "break", "continue", "new", "class", "extends", "super", "this", "typeof",
        "instanceof", "in", "of", "try", "catch", "finally", "throw", "async", "await", "yield",
        "import", "export", "from", "default", "void", "delete", "null", "undefined", "true",
        "false",
    ],
    types: &["string", "number", "boolean", "any", "unknown", "never", "interface", "type", "enum"],
    line_comments: &["//"],
    block_comment: true,
    char_literal: false,
};

const JAVA: LangSpec = LangSpec {
    names: &["java"],
    keywords: &[
        "public", "private", "protected", "class", "interface", "extends", "implements", "static",
        "final", "void", "return", "if", "else", "for", "while", "do", "switch", "case", "break",
        "continue", "new", "this", "super", "try", "catch", "finally", "throw", "throws",
        "import", "package", "abstract", "enum", "instanceof", "true", "false", "null",
    ],
    types: &["int", "long", "short", "byte", "float", "double", "boolean", "char", "String", "Object"],
    line_comments: &["//"],
    block_comment: true,
    char_literal: true,
};

const C_FAMILY: LangSpec = LangSpec {
    names: &["c", "cpp", "c++", "cxx", "cc", "h", "hpp"],
    keywords: &[
        "int", "void", "return", "if", "else", "for", "while", "do", "switch", "case", "break",
        "continue", "struct", "union", "enum", "typedef", "static", "extern", "const", "volatile",
        "sizeof", "class", "public", "private", "protected", "virtual", "template", "typename",
        "namespace", "using", "new", "delete", "this", "true", "false", "nullptr", "inline",
        "auto",
    ],
    types: &["char", "short", "long", "float", "double", "bool", "size_t", "string", "vector"],
    line_comments: &["//"],
    block_comment: true,
    char_literal: true,
};

const GO: LangSpec = LangSpec {
    names: &["go", "golang"],
    keywords: &[
        "func", "var", "const", "type", "struct", "interface", "map", "chan", "go", "defer",
        "return", "if", "else", "for", "range", "break", "continue", "switch", "case", "default",
        "select", "package", "import", "nil", "true", "false",
    ],
    types: &["string", "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16",
           "uint32", "uint64", "float32", "float64", "byte", "rune", "bool", "error"],
    line_comments: &["//"],
    block_comment: true,
    char_literal: true,
};

const VERILOG: LangSpec = LangSpec {
    names: &["verilog", "systemverilog", "sv"],
    keywords: &[
        "module", "endmodule", "input", "output", "inout", "wire", "reg", "logic", "assign",
        "always", "always_ff", "always_comb", "begin", "end", "if", "else", "case", "endcase",
        "for", "while", "parameter", "localparam", "typedef", "enum", "struct", "package",
        "import", "function", "endfunction", "task", "endtask", "posedge", "negedge", "initial",
    ],
    types: &["bit", "byte", "shortint", "int", "longint", "integer", "time"],
    line_comments: &["//"],
    block_comment: true,
    char_literal: false,
};

const SQL: LangSpec = LangSpec {
    names: &["sql"],
    keywords: &[
        "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
        "CREATE", "TABLE", "INDEX", "DROP", "ALTER", "PRIMARY", "KEY", "NOT", "NULL", "JOIN",
        "LEFT", "RIGHT", "INNER", "OUTER", "ON", "GROUP", "BY", "ORDER", "HAVING", "LIMIT",
        "CASE", "WHEN", "THEN", "ELSE", "END", "AS", "AND", "OR",
    ],
    types: &["INT", "INTEGER", "TEXT", "VARCHAR", "CHAR", "REAL", "BLOB", "BOOLEAN", "DATE"],
    line_comments: &["--"],
    block_comment: true,
    char_literal: false,
};

const LUA: LangSpec = LangSpec {
    names: &["lua"],
    keywords: &[
        "local", "function", "end", "if", "then", "else", "elseif", "for", "while", "do",
        "return", "break", "in", "and", "or", "not", "nil", "true", "false", "repeat", "until",
    ],
    types: &["string", "number", "boolean", "table"],
    line_comments: &["--"],
    block_comment: false,
    char_literal: false,
};

const SHELL: LangSpec = LangSpec {
    names: &["shell", "bash", "sh", "zsh"],
    keywords: &[
        "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac",
        "function", "return", "export", "local", "echo", "cd", "in", "and", "or", "not",
    ],
    types: &[],
    line_comments: &["#"],
    block_comment: false,
    char_literal: false,
};

/// The `text` tag code imported from Word/PDF carries: prose or unhighlightable code, so no word
/// is a keyword and `#`/`--` open no comment. Without this row it fell through to Rust and
/// highlighted English words like `in`, `as` and `for`.
const TEXT: LangSpec = LangSpec {
    names: &["text", "plain", "txt", "none", "output"],
    keywords: &[],
    types: &[],
    line_comments: &[],
    block_comment: false,
    char_literal: false,
};

/// Every recognised language row; add new highlighting as a row here, never a branch below.
const LANGUAGES: &[&LangSpec] = &[
    &TEXT, &RUST, &PYTHON, &JAVASCRIPT, &JAVA, &C_FAMILY, &GO, &VERILOG, &SQL, &LUA, &SHELL,
];

/// Every keyword/type across all rows, for the language-agnostic entry point.
fn in_any(spec: fn(&LangSpec) -> &'static [&'static str], word: &str) -> bool {
    LANGUAGES.iter().any(|lang| spec(lang).contains(&word))
}

fn spec_for(language: &str) -> &LangSpec {
    let tag = language.trim().to_ascii_lowercase();
    LANGUAGES
        .iter()
        .find(|lang| lang.names.contains(&tag.as_str()))
        .copied()
        .unwrap_or(&RUST)
}

/// Classifies one line of source code into contiguous non-overlapping `(byte_range, SyntaxKind)` spans.
pub fn highlight_code_line(line: &str) -> Vec<(Range<usize>, SyntaxKind)> {
    highlight_with(line, None)
}

/// [`highlight_code_line`] for a named language (`"rust"`, `"python"`, …; unknown tags use the
/// shared keyword table).
pub fn highlight_code_line_for(language: &str, line: &str) -> Vec<(Range<usize>, SyntaxKind)> {
    highlight_with(line, Some(spec_for(language)))
}

fn highlight_with(line: &str, named: Option<&LangSpec>) -> Vec<(Range<usize>, SyntaxKind)> {
    if line.is_empty() {
        return Vec::new();
    }
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out: Vec<(Range<usize>, SyntaxKind)> = Vec::new();
    let mut i = 0usize;

    let line_opener = |at: usize| -> bool {
        named.is_some_and(|spec| {
            spec.line_comments.iter().any(|c| line[at..].starts_with(c))
        }) || named.is_none()
            && (line[at..].starts_with("//") || bytes[at] == b'#')
    };
    let is_keyword = |word: &str| match named {
        Some(spec) => spec.keywords.contains(&word),
        None => in_any(|s| s.keywords, word),
    };
    let is_type = |word: &str| match named {
        Some(spec) => spec.types.contains(&word),
        None => in_any(|s| s.types, word),
    };

    while i < len {
        // Line comment: only outside a string — a `#` inside quotes is text, not a comment
        // opener (the string arm below consumes quoted spans whole, `#` included).
        if line_opener(i) {
            push_span(&mut out, i..len, SyntaxKind::Comment);
            break;
        }
        // Same-line block comment (`/* … */`), consumed whole for the same reason.
        let block_ok = named.is_none_or(|spec| spec.block_comment);
        if block_ok && line[i..].starts_with("/*") {
            let close = line[i + 2..].find("*/").map_or(len, |rel| i + 2 + rel + 2);
            push_span(&mut out, i..close, SyntaxKind::Comment);
            i = close;
            continue;
        }
        // String or char literal (`"` or `'`, backslash-escaped): consumed whole so a comment
        // marker or keyword inside one is never classified separately. In a char-literal
        // language a `'` that is not `'x'`/`'\n'`-shaped is a lifetime, plain punctuation.
        let opens_string = bytes[i] == b'"'
            || bytes[i] == b'`'
            || (bytes[i] == b'\''
                && !(named.is_some_and(|spec| spec.char_literal) && !char_literal_at(line, i)));
        if opens_string {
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
            let kind = if is_keyword(word) {
                SyntaxKind::Keyword
            } else if is_type(word) {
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

/// Whether the `'` at `i` opens a char literal: exactly one char (or one escape) then `'`.
fn char_literal_at(line: &str, i: usize) -> bool {
    let rest = &line[i + 1..];
    if let Some(stripped) = rest.strip_prefix('\\') {
        // `'\n'`, `'\''`, `'\\'`, `'\u{61}'`: a closing quote soon after the backslash.
        return stripped.find('\'').is_some_and(|rel| rel <= 10);
    }
    let mut chars = rest.chars();
    matches!((chars.next(), chars.next()), (Some(_), Some('\'')))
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

    fn kind_of(line: &str, spans: &[(Range<usize>, SyntaxKind)], needle: &str) -> Option<SyntaxKind> {
        spans.iter().find(|(r, _)| &line[r.clone()] == needle).map(|(_, k)| *k)
    }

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

    /// One row per language: `(language, line, token, expected kind)`. The same token must mean
    /// different things in different rows (`#` comments in Python, not Rust; `let` is Rust/JS).
    #[test]
    fn per_language_tables() {
        use SyntaxKind::{Comment, Keyword, Number, Plain, String, Type};
        let cases: [(&str, &str, &str, SyntaxKind); 18] = [
            ("rust", "let x: u32 = 1;", "let", Keyword),
            ("rust", "let x: u32 = 1;", "u32", Type),
            ("python", "def f(): # go", "def", Keyword),
            ("python", "def f(): # go", "# go", Comment),
            ("python", "x = '# not comment'", "'# not comment'", String),
            ("javascript", "const s = `hi`; // yo", "const", Keyword),
            ("javascript", "const s = `hi`; // yo", "`hi`", String),
            ("java", "public int n = 42;", "public", Keyword),
            ("java", "public int n = 42;", "int", Type),
            ("java", "public int n = 42;", "42", Number),
            ("c++", "class Foo { int x; };", "class", Keyword),
            ("go", "func main() { defer done() }", "func", Keyword),
            ("go", "func main() { defer done() }", "defer", Keyword),
            ("lua", "local x = 1 -- set", "local", Keyword),
            ("lua", "local x = 1 -- set", "-- set", Comment),
            ("sql", "SELECT name FROM t;", "SELECT", Keyword),
            ("verilog", "module m; endmodule", "module", Keyword),
            ("rust", "fn f() /* note */ {}", "/* note */", Comment),
        ];
        for (lang, line, needle, expected) in cases {
            let spans = highlight_code_line_for(lang, line);
            assert_eq!(spans.iter().map(|(r, _)| r.len()).sum::<usize>(), line.len(), "{lang}: {line:?}");
            assert_eq!(kind_of(line, &spans, needle), Some(expected), "{lang}: {line:?} token {needle:?}");
        }
        // A lifetime is not a char literal: `&'a str = "hi"` must not open a string at `'a`
        // and close it at the `"` before `hi`, inverting which text is the string.
        let lifetime = "let x: &'a str = \"hi\";";
        let spans = highlight_code_line_for("rust", lifetime);
        let kind_at = |needle: &str| {
            let at = lifetime.find(needle).unwrap_or(usize::MAX);
            spans.iter().find(|(r, _)| r.start <= at && at < r.end).map(|(_, k)| *k)
        };
        assert_eq!(kind_at("'a"), Some(SyntaxKind::Plain), "lifetime is plain punctuation");
        assert_eq!(kind_at("\"hi\""), Some(SyntaxKind::String), "the real string after it");
        // ...while a genuine char literal still reads as one.
        let ch = "let c = 'x';";
        let spans = highlight_code_line_for("rust", ch);
        assert_eq!(kind_of(ch, &spans, "'x'"), Some(SyntaxKind::String), "char literal stays a string");
        // A Python keyword is plain in Rust, and `#` opens no comment there. (Adjacent plain
        // spans merge, so look up by containment, not exact span text.)
        let rust_line = "def x # y";
        let spans = highlight_code_line_for("rust", rust_line);
        for needle in ["def", "#"] {
            let at = rust_line.find(needle).unwrap_or(usize::MAX);
            let kind = spans.iter().find(|(r, _)| r.start <= at && at < r.end).map(|(_, k)| *k);
            assert_eq!(kind, Some(Plain), "rust token {needle:?}");
        }
        // `text` (Word/PDF imported code) highlights nothing: keywords and comment openers alike.
        let text_line = "fn as in for # note";
        let spans = highlight_code_line_for("text", text_line);
        for needle in ["fn", "as", "# note"] {
            let at = text_line.find(needle).unwrap_or(usize::MAX);
            let kind = spans.iter().find(|(r, _)| r.start <= at && at < r.end).map(|(_, k)| *k);
            assert_eq!(kind, Some(Plain), "text token {needle:?}");
        }
    }
}
