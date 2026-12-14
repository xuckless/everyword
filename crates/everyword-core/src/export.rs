//! Pure, portable exports of a [`Document`]: plain text, Markdown, and standalone HTML.
//!
//! Each format is a row of declarative syntax tables read by one small walker, so adding a
//! format means adding rows, not another document traversal.

use crate::FormatFlag;
use crate::document::{BlockKind, Document, InlineRun};
use crate::style::ListKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    PlainText,
    Markdown,
    Html,
}

impl ExportFormat {
    pub const ALL: [Self; 3] = [Self::PlainText, Self::Markdown, Self::Html];

    pub fn extension(self) -> &'static str {
        match self {
            Self::PlainText => "txt",
            Self::Markdown => "md",
            Self::Html => "html",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PlainText => "Plain text",
            Self::Markdown => "Markdown",
            Self::Html => "Web page (HTML)",
        }
    }

    pub fn render(self, doc: &Document) -> String {
        match self {
            Self::PlainText => plain_text(doc),
            Self::Markdown => markdown(doc),
            Self::Html => html(doc),
        }
    }
}

/// Built-in paragraph styles with a semantic heading level; every other style is a paragraph.
const HEADING_LEVELS: [(&str, usize); 4] =
    [("title", 1), ("heading-1", 2), ("heading-2", 3), ("heading-3", 4)];

fn heading_level(style: &str) -> Option<usize> {
    HEADING_LEVELS
        .iter()
        .find(|(id, _)| *id == style)
        .map(|(_, level)| *level)
}

fn plain_text(doc: &Document) -> String {
    let prefixes = doc.resolved_prefixes();
    doc.blocks
        .iter()
        .zip(prefixes)
        .map(|(block, prefix)| {
            let text = match &block.kind {
                BlockKind::Checklist(list) => list
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| format!("{}{}", crate::document::ChecklistBlock::marker(&list.items, i), item.text))
                    .collect::<Vec<_>>()
                    .join("\n"),
                BlockKind::TableOfContents(toc) => doc
                    .toc_entries(toc, &|_| None)
                    .iter()
                    .map(|e| e.text.clone())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => block.plain_text(),
            };
            format!("{}{text}", prefix.unwrap_or_default())
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Inline Markdown delimiters per flag, outermost first.
const MD_MARKS: [(FormatFlag, &str); 3] = [
    (FormatFlag::Bold, "**"),
    (FormatFlag::Italic, "*"),
    (FormatFlag::Strikethrough, "~~"),
];

fn md_escape(text: &str) -> String {
    // Inline escapes everywhere, plus line-start escapes: a block must not be reinterpreted
    // as a list/heading just because a soft-broken line starts with `-`, `+`, or `1.`.
    let mut out = String::with_capacity(text.len());
    for (line_idx, line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let bytes: Vec<char> = line.chars().collect();
        // Line-start structure may hide behind a few leading spaces (` - dash`,
        // `  1. numbered` still reopen lists), so the marker that counts is the first
        // non-space char of the line.
        let first: usize = bytes.iter().take_while(|c| **c == ' ').count();
        // Ordered-list marker `1.` / `1)` there: escape the punctuation.
        let digits: usize = bytes[first..].iter().take_while(|c| c.is_ascii_digit()).count();
        let ordered_punct = (digits > 0 && first + digits < bytes.len() && matches!(bytes[first + digits], '.' | ')'))
            .then_some(first + digits);
        // A line of nothing but `=` under text is a setext heading underline.
        let setext = bytes.len() > first && bytes[first..].iter().all(|c| *c == '=');
        for (i, &c) in bytes.iter().enumerate() {
            let line_start_escape = (i == first && (matches!(c, '-' | '+') || (setext && c == '=')))
                || Some(i) == ordered_punct;
            if line_start_escape || "\\`*_[]<>#|~".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

/// A Markdown link destination that cannot break out of its `(...)`: angle-bracket wrapped, with
/// the characters that would end or escape it percent-encoded.
fn md_destination(dest: &str) -> String {
    let encoded: String = dest.chars().fold(String::with_capacity(dest.len()), |mut out, c| {
        match c {
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '\n' => out.push_str("%0A"),
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            // A trailing backslash would escape the closing `>` of the angle destination.
            '\\' => out.push_str("%5C"),
            _ => out.push(c),
        }
        out
    });
    format!("<{encoded}>")
}

/// Escapes a font family for a single-quoted CSS string inside a double-quoted HTML attribute:
/// backslashes doubled, quotes backslash-escaped, so the value cannot terminate the string and
/// inject further declarations.
fn css_family(family: &str) -> String {
    html_escape(family).replace('\\', "\\\\").replace('\'', "\\'")
}

fn md_runs(runs: &[InlineRun]) -> String {
    runs.iter()
        .filter(|r| !r.text.is_empty())
        .map(|r| {
            // A link wraps the span's markup: [`code`](dest), [**bold**](dest).
            let wrap_link = |inner: String| match &r.format.link {
                Some(href) => format!("[{inner}]({})", md_destination(href)),
                None => inner,
            };
            if r.format.has(FormatFlag::InlineCode) {
                // The fence outlasts every backtick run in the text (never rewrite the text
                // itself), padded when the text itself starts or ends with a backtick.
                let longest = r.text.split(|c: char| c != '`').map(str::len).max().unwrap_or(0);
                let fence = "`".repeat(longest + 1);
                return wrap_link(if r.text.starts_with('`') || r.text.ends_with('`') {
                    format!("{fence} {} {fence}", r.text)
                } else {
                    format!("{fence}{}{fence}", r.text)
                });
            }
            // Delimiters must hug the text, so surrounding whitespace stays outside them.
            let body = r.text.trim();
            if body.is_empty() {
                return r.text.clone();
            }
            let lead = &r.text[..r.text.len() - r.text.trim_start().len()];
            let trail = &r.text[r.text.trim_end().len()..];
            let marks: String = MD_MARKS
                .iter()
                .filter(|(flag, _)| r.format.has(*flag))
                .map(|(_, m)| *m)
                .collect();
            let closing: String = marks.chars().rev().collect();
            let inner = wrap_link(format!("{marks}{}{closing}", md_escape(body).replace('\n', "  \n")));
            format!("{lead}{inner}{trail}")
        })
        .collect()
}

fn markdown(doc: &Document) -> String {
    let prefixes = doc.resolved_prefixes();
    let mut out: Vec<String> = Vec::new();
    for (idx, (block, prefix)) in doc.blocks.iter().zip(prefixes).enumerate() {
        let text = match &block.kind {
            BlockKind::Paragraph {
                runs, indent_level, ..
            } => {
                let body = md_runs(runs);
                let list = doc.effective_list_kind(idx);
                let pad = "  ".repeat(usize::from(*indent_level));
                if let Some(level) = heading_level(block.style.as_str()) {
                    format!("{} {}{body}", "#".repeat(level), prefix.unwrap_or_default())
                } else if block.style.as_str() == "quote" {
                    // Every line carries the quote marker, or continuation lines fall out of it.
                    format!("> {}", body.replace('\n', "\n> "))
                } else if list.has_marker() {
                    let marker = match list {
                        ListKind::Bullet | ListKind::Dash => "-".to_string(),
                        _ => prefix.unwrap_or_default().trim().replace(')', "."),
                    };
                    // Continuation lines indent under the item text, staying inside it.
                    let cont = format!("\n{}{}", pad, " ".repeat(marker.chars().count() + 1));
                    format!("{pad}{marker} {}", body.replace('\n', &cont))
                } else {
                    format!("{}{body}", prefix.map(|p| md_escape(&p)).unwrap_or_default())
                }
            }
            BlockKind::Code(code) => {
                // The fence must outlast any backtick run in the source, and the language tag is
                // a bare token (no backticks, spaces or newlines to break out of the fence).
                let longest_run = code
                    .source
                    .split(|c: char| c != '`')
                    .map(str::len)
                    .max()
                    .unwrap_or(0);
                let fence = "`".repeat((longest_run + 1).max(3));
                let language: String = code
                    .language
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '.'))
                    .collect();
                format!("{fence}{language}\n{}\n{fence}", code.source)
            }
            BlockKind::Table(table) => {
                // Every row is padded/truncated to `cols` cells and newlines flattened, so a
                // cell (or a table with no rows at all) can never split or shorten a row.
                let row = |cells: &[String]| {
                    let padded: Vec<String> = cells
                        .iter()
                        .map(|c| md_escape(&c.replace('\n', " ")))
                        .chain(std::iter::repeat_n(String::new(), table.cols))
                        .take(table.cols)
                        .collect();
                    format!("| {} |", padded.join(" | "))
                };
                let empty: Vec<String> = Vec::new();
                // GitHub tables require a header row; a headerless table's first row serves
                // as it instead of inventing a phantom empty header above the data.
                let (head, body): (&[String], &[Vec<String>]) = match table.cells.split_first() {
                    Some((first, rest)) => (first, rest),
                    None => (&empty, &[]),
                };
                let rule = format!("|{}", " --- |".repeat(table.cols));
                std::iter::once(row(head))
                    .chain(std::iter::once(rule))
                    .chain(body.iter().map(|r| row(r)))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            BlockKind::Image(img) => {
                // Imported bytes travel with the Markdown as a self-contained data URL; a
                // built-in drawing keeps its asset id (the figure well stands in for it).
                let destination = if img.asset_bytes.is_empty() {
                    img.asset_id.clone()
                } else {
                    format!(
                        "data:{};base64,{}",
                        image_mime(&img.asset_format),
                        base64(&img.asset_bytes)
                    )
                };
                format!("![{}]({})", md_escape(&img.alt_text), md_destination(&destination))
            }
            BlockKind::Divider => "---".to_string(),
            BlockKind::Checklist(list) => list
                .items
                .iter()
                // Continuation lines indent under the item text; a newline can never inject
                // a sibling item.
                .map(|item| {
                    format!(
                        "- [{}] {}",
                        if item.done { "x" } else { " " },
                        md_escape(&item.text).replace('\n', "\n    ")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            BlockKind::Math(math) => {
                // A literal $ inside the source must not terminate the math span early.
                let source = math.source.replace('$', "\\$");
                if math.display {
                    format!("$$\n{source}\n$$")
                } else {
                    format!("${source}$")
                }
            }
            BlockKind::TableOfContents(toc) => doc
                .toc_entries(toc, &|_| None)
                .iter()
                .map(|e| format!("{}- {}", "  ".repeat(usize::from(e.level.saturating_sub(1))), md_escape(&e.text)))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        out.push(text);
    }
    let mut md = format!("<!-- {} -->\n\n", doc.title.replace("--", "—"));
    md.push_str(&out.join("\n\n"));
    md.push('\n');
    md
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Standard padded base64 (RFC 4648) for a self-contained `data:` URL; no encoder dependency for
/// the one place the export needs it.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b1 = u32::from(chunk[0]);
        let b2 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b3 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b1 << 16) | (b2 << 8) | b3;
        for (shift, pad) in [(18, false), (12, false), (6, chunk.len() < 2), (0, chunk.len() < 3)] {
            if pad {
                out.push('=');
            } else {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            }
        }
    }
    out
}

fn image_mime(format: &str) -> &'static str {
    match format {
        "jpeg" | "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        _ => "image/png",
    }
}

/// The figure as HTML: imported bytes become a `data:` image clipped to its crop window; built-in
/// drawings keep the paper well's figure placeholder.
fn html_figure(img: &crate::ImageBlock) -> String {
    let caption = format!("<figcaption>{}</figcaption>", html_escape(&img.alt_text));
    if img.asset_bytes.is_empty() {
        return format!(
            "<figure style=\"width:{}pt\"><div class=\"ew-figure\" style=\"height:{}pt\"></div>{caption}</figure>",
            img.display_width_pt, img.display_height_pt
        );
    }
    let crop = img.crop.clamped();
    let (width, height) = (img.display_width_pt, img.display_height_pt);
    let visible_w = width * crop.width;
    let visible_h = height * crop.height;
    let left = 0.0 - width * crop.left;
    let top = 0.0 - height * crop.top;
    let mime = image_mime(&img.asset_format);
    let data = base64(&img.asset_bytes);
    format!(
        "<figure style=\"width:{visible_w}pt\"><div class=\"ew-crop\" style=\"width:{visible_w}pt;height:{visible_h}pt\">\
         <img src=\"data:{mime};base64,{data}\" alt=\"{}\" style=\"left:{left}pt;top:{top}pt;width:{width}pt;height:{height}pt\">\
         </div>{caption}</figure>",
        html_escape(&img.alt_text)
    )
}

/// Inline HTML wrappers per flag, outermost first.
const HTML_TAGS: [(FormatFlag, &str); 5] = [
    (FormatFlag::Bold, "strong"),
    (FormatFlag::Italic, "em"),
    (FormatFlag::Underline, "u"),
    (FormatFlag::Strikethrough, "s"),
    (FormatFlag::InlineCode, "code"),
];

fn html_runs(runs: &[InlineRun]) -> String {
    runs.iter()
        .filter(|r| !r.text.is_empty())
        .map(|r| {
            let mut inner = html_escape(&r.text).replace('\n', "<br>");
            for (flag, tag) in HTML_TAGS.iter().rev() {
                if r.format.has(*flag) {
                    inner = format!("<{tag}>{inner}</{tag}>");
                }
            }
            let css: Vec<String> = [
                r.format.text_rgb.map(|c| format!("color:#{c:06x}")),
                r.format.highlight_rgb.map(|c| format!("background:#{c:06x}")),
                r.format
                    .font_family
                    .as_ref()
                    .map(|f| format!("font-family:'{}'", css_family(f))),
            ]
            .into_iter()
            .flatten()
            .collect();
            let styled = if css.is_empty() {
                inner
            } else {
                format!("<span style=\"{}\">{inner}</span>", css.join(";"))
            };
            match &r.format.link {
                Some(href) => format!("<a href=\"{}\">{styled}</a>", html_escape(href)),
                None => styled,
            }
        })
        .collect()
}

fn html(doc: &Document) -> String {
    let prefixes = doc.resolved_prefixes();
    let mut body = String::new();
    for (idx, (block, prefix)) in doc.blocks.iter().zip(prefixes).enumerate() {
        let style = doc.styles.get(&block.style);
        let page_break = matches!(
            block.kind,
            BlockKind::Paragraph {
                page_break_before: true,
                ..
            }
        );
        if page_break {
            body.push_str("<div style=\"break-before:page\"></div>\n");
        }
        let html_block = match &block.kind {
            BlockKind::Paragraph { runs, .. } => {
                let tag = heading_level(block.style.as_str())
                    .map(|l| format!("h{l}"))
                    .unwrap_or_else(|| {
                        if block.style.as_str() == "quote" { "blockquote" } else { "p" }.into()
                    });
                let mut css = vec![format!("text-align:{}", doc.effective_align(idx).css())];
                let indent = doc.effective_indent_pt(idx);
                if indent > 0.0 {
                    css.push(format!("margin-left:{indent}pt"));
                }
                if let Some(s) = style {
                    css.push(format!(
                        "font-size:{}pt;line-height:{};color:#{:06x}",
                        s.font_size_pt, s.line_height, s.text_rgb
                    ));
                    if let Some(bg) = s.decoration.background_rgb {
                        css.push(format!("background:#{bg:06x};padding:{}pt", s.decoration.padding_pt));
                    }
                    if let Some(accent) = s.decoration.left_accent_rgb {
                        css.push(format!("border-left:{}pt solid #{accent:06x}", s.decoration.left_accent_pt));
                    }
                }
                let marker = prefix
                    .map(|p| format!("<span class=\"ew-marker\">{}</span>", html_escape(&p)))
                    .unwrap_or_default();
                format!(
                    "<{tag} class=\"ew-{}\" style=\"{}\">{marker}{}</{tag}>",
                    html_escape(block.style.as_str()),
                    css.join(";"),
                    html_runs(runs)
                )
            }
            BlockKind::Code(code) => format!(
                "<pre><code class=\"language-{}\">{}</code></pre>",
                html_escape(&code.language),
                html_escape(&code.source)
            ),
            BlockKind::Table(table) => {
                let rows: String = table
                    .cells
                    .iter()
                    .enumerate()
                    .map(|(r, cells)| {
                        let tag = if r == 0 && table.header_row { "th" } else { "td" };
                        let cells: String = cells
                            .iter()
                            .map(|c| format!("<{tag}>{}</{tag}>", html_escape(c)))
                            .collect();
                        format!("<tr>{cells}</tr>")
                    })
                    .collect();
                format!("<table>{rows}</table>")
            }
            BlockKind::Image(img) => html_figure(img),
            BlockKind::Divider => "<hr>".to_string(),
            BlockKind::Checklist(list) => {
                let items: String = list
                    .items
                    .iter()
                    .map(|item| {
                        let mark = if item.done { "☑" } else { "☐" };
                        format!("<li>{mark} {}</li>", html_escape(&item.text))
                    })
                    .collect();
                format!("<ul class=\"ew-checklist\">{items}</ul>")
            }
            BlockKind::Math(math) => {
                format!("<p class=\"ew-math\">{}</p>", html_escape(&math.source))
            }
            BlockKind::TableOfContents(toc) => {
                let items: String = doc
                    .toc_entries(toc, &|_| None)
                    .iter()
                    .map(|e| {
                        format!(
                            "<li style=\"margin-left:{}pt\">{}</li>",
                            usize::from(e.level.saturating_sub(1)) * 18,
                            html_escape(&e.text)
                        )
                    })
                    .collect();
                format!("<nav class=\"ew-toc\"><ul>{items}</ul></nav>")
            }
        };
        body.push_str(&html_block);
        body.push('\n');
    }
    let page = &doc.page_setup;
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>\n\
         @page {{ size: {}pt {}pt; margin: {}pt {}pt {}pt {}pt; }}\n\
         body {{ font-family: Georgia, 'Times New Roman', serif; max-width: {}pt; margin: 2em auto; }}\n\
         table {{ border-collapse: collapse; width: 100%; }} th, td {{ border: 1px solid #ccc; padding: 4pt 6pt; }}\n\
         pre {{ background: #f3f3ef; padding: 8pt; }} .ew-figure {{ background: #141619; border-radius: 4pt; }}\n\
         .ew-crop {{ position: relative; overflow: hidden; border-radius: 4pt; }} .ew-crop img {{ position: absolute; }}\n\
         </style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        html_escape(&doc.title),
        page.width_pt,
        page.height_pt,
        page.margins.top_pt,
        page.margins.right_pt,
        page.margins.bottom_pt,
        page.margins.left_pt,
        page.content_width_pt(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocPos, FormatFlag, StyleSet};

    fn doc() -> Result<Document, crate::CoreError> {
        let mut d = Document::new("x", "Spec <1>", StyleSet::assignment_qa_preset());
        d.push_paragraph("title", "Report")?;
        let p = d.push_paragraph("body", "plain bold *star*")?;
        d.toggle_inline_format(p, 6..10, FormatFlag::Bold)?;
        d.mutate_format_doc_range(DocPos::at(1, 0), DocPos::at(1, 5), |f| f.highlight_rgb = Some(0xfef08a));
        let _ = d.push_paragraph("question", "Why?");
        let _ = d.push_paragraph("body", "first");
        let _ = d.push_paragraph("body", "second");
        for idx in [3, 4] {
            if let BlockKind::Paragraph { list_override, .. } = &mut d.blocks[idx].kind {
                *list_override = Some(ListKind::Decimal);
            }
        }
        let _ = d.push_code_block("rust", "fn a() {}", false);
        let t = d.insert_table_after(5, 2, 2, true);
        let _ = d.replace_table_cell_range(t, 2, 0..0, "a|b");
        d.insert_divider_after(6);
        Ok(d)
    }

    #[test]
    fn exports_render_each_block_kind() -> Result<(), crate::CoreError> {
        let d = doc()?;
        let cases: [(ExportFormat, &[&str]); 3] = [
            (
                ExportFormat::PlainText,
                &["Report", "plain bold *star*", "Q1. Why?", "1.  first", "2.  second", "fn a() {}"],
            ),
            (
                ExportFormat::Markdown,
                &[
                    "# Report",
                    "plain **bold** \\*star\\*",
                    "Q1. Why?",
                    "1. first",
                    "2. second",
                    "```rust\nfn a() {}\n```",
                    "| Column 1 | Column 2 |\n| --- | --- |\n| a\\|b |  |",
                    "\n---",
                ],
            ),
            (
                ExportFormat::Html,
                &[
                    "<title>Spec &lt;1&gt;</title>",
                    "<h1 class=\"ew-title\"",
                    "<span style=\"background:#fef08a\">plain</span> <strong>bold</strong> *star*</p>",
                    "<span class=\"ew-marker\">Q1. </span>Why?",
                    "<pre><code class=\"language-rust\">fn a() {}</code></pre>",
                    "<tr><th>Column 1</th><th>Column 2</th></tr><tr><td>a|b</td><td></td></tr>",
                    "<hr>",
                ],
            ),
        ];
        for (format, needles) in cases {
            let out = format.render(&d);
            for needle in needles {
                assert!(out.contains(needle), "{format:?} missing {needle:?} in:\n{out}");
            }
        }
        Ok(())
    }

    #[test]
    fn html_embeds_imported_image_bytes_and_its_crop() -> Result<(), crate::CoreError> {
        let mut d = Document::new("fig", "Figure", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "before")?;
        d.insert_image_after(
            0,
            crate::ImageBlock {
                asset_id: "photo.png".into(),
                alt_text: "A <photo>".into(),
                intrinsic: crate::ImageDimensions { width_px: 200, height_px: 100 },
                display_width_pt: 100.0,
                display_height_pt: 50.0,
                visual: crate::ImageVisualKind::External,
                align: Default::default(),
                crop: crate::ImageCrop { left: 0.25, top: 0.0, width: 0.5, height: 0.5 },
                page_break_before: false,
                asset_bytes: vec![1, 2, 3],
                asset_format: "png".into(),
            },
        );
        let html = ExportFormat::Html.render(&d);
        for needle in [
            "src=\"data:image/png;base64,AQID\"",
            "alt=\"A &lt;photo&gt;\"",
            "class=\"ew-crop\" style=\"width:50pt;height:25pt\"",
            "left:-25pt;top:0pt;width:100pt;height:50pt",
        ] {
            assert!(html.contains(needle), "missing {needle:?} in:\n{html}");
        }
        // Markdown carries the same bytes as a self-contained data URL.
        let md = ExportFormat::Markdown.render(&d);
        assert!(
            md.contains("![A \\<photo\\>](<data:image/png;base64,AQID>)"),
            "markdown image data URL missing:\n{md}"
        );
        // A built-in drawing has no bytes, so it keeps the paper well's placeholder.
        let mut figure = d.clone();
        if let BlockKind::Image(img) = &mut figure.blocks[1].kind {
            img.asset_bytes.clear();
        }
        assert!(ExportFormat::Html.render(&figure).contains("class=\"ew-figure\""));
        Ok(())
    }

    #[test]
    fn exports_cannot_be_broken_out_of() -> Result<(), crate::CoreError> {
        let mut d = Document::new("x", "T", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "styled")?;
        d.mutate_format_doc_range(DocPos::at(0, 0), DocPos::at(0, 6), |f| {
            f.font_family = Some("x';background:url(http://evil)".into());
        });
        let _ = d.push_code_block("rust`bad\n", "let s = \"```\";", false);
        let t = d.insert_table_after(1, 2, 2, true);
        let _ = d.replace_table_cell_range(t, 0, 0..8, "a\nb|c");
        d.insert_image_after(2, crate::ImageBlock {
            asset_id: "evil) ![x](http://bad".into(),
            alt_text: "cap".into(),
            intrinsic: crate::ImageDimensions { width_px: 10, height_px: 10 },
            display_width_pt: 10.0,
            display_height_pt: 10.0,
            visual: Default::default(),
            align: Default::default(),
            crop: Default::default(),
            page_break_before: false,
            asset_bytes: Vec::new(),
            asset_format: String::new(),
        });

        let md = ExportFormat::Markdown.render(&d);
        assert!(md.contains("| a b\\|c |"), "cell newline flattened, pipe escaped:\n{md}");
        assert!(md.contains("![cap](<evil%29%20![x]%28http://bad>)"), "destination encoded:\n{md}");
        assert!(md.contains("````rustbad\nlet s = \"```\";\n````"), "fence outlasts source backticks:\n{md}");

        let html = ExportFormat::Html.render(&d);
        assert!(html.contains("font-family:'x\\';background:url(http://evil)'"), "CSS string escaped:\n{html}");

        // A header-row table with no cells at all renders an empty padded row instead of panicking.
        let mut broken = Document::new("b", "B", StyleSet::default_presets());
        let _ = broken.push_paragraph("body", "x")?;
        broken.insert_table_after(0, 1, 2, true);
        if let BlockKind::Table(table) = &mut broken.blocks[1].kind {
            table.cells.clear();
        }
        let md = ExportFormat::Markdown.render(&broken);
        assert!(md.contains("|  |  |\n| --- | --- |"), "empty table padded:\n{md}");
        Ok(())
    }

    #[test]
    fn markdown_lines_cannot_be_reinterpreted_as_structure() -> Result<(), crate::CoreError> {
        let mut d = Document::new("x", "T", StyleSet::default_presets());
        let _ = d.push_paragraph("quote", "first\nsecond")?;
        let _ = d.push_paragraph("body", "- dash\n1. numbered\nplain 1.5 here")?;
        let _ = d.push_paragraph("body", "intro\n - indented dash\n  2. indented number")?;
        let _ = d.push_paragraph("body", "title words\n===")?;
        d.insert_checklist_after(1, vec![crate::ChecklistItem::new("item\n- injected", false)]);

        let md = ExportFormat::Markdown.render(&d);
        assert!(md.contains("> first"), "quote first line:\n{md}");
        assert!(md.contains("\n> second"), "quote continuation stays quoted:\n{md}");
        assert!(md.contains("\\- dash"), "line-leading dash escaped:\n{md}");
        assert!(md.contains("1\\. numbered"), "ordered marker escaped:\n{md}");
        assert!(md.contains("plain 1.5 here"), "mid-line digits untouched:\n{md}");
        assert!(md.contains("\\- indented dash"), "indented dash cannot reopen a list:\n{md}");
        assert!(md.contains("2\\. indented number"), "indented number cannot reopen a list:\n{md}");
        assert!(md.contains("\\==="), "an all-= line cannot become a setext heading:\n{md}");
        assert!(md.contains("\n    \\- injected"), "checklist newline cannot inject an item:\n{md}");
        Ok(())
    }

    #[test]
    fn exports_render_generated_toc() -> Result<(), crate::CoreError> {
        let mut d = Document::new("x", "T", StyleSet::default_presets());
        d.push_paragraph("heading-1", "Alpha")?;
        d.push_paragraph("heading-2", "Beta")?;
        d.insert_toc_after(1, crate::TocBlock::default());

        let plain = ExportFormat::PlainText.render(&d);
        assert!(plain.contains("Alpha\n\nBeta\n\nAlpha\nBeta"), "plain text lists entries:\n{plain}");
        let md = ExportFormat::Markdown.render(&d);
        assert!(md.contains("- Alpha\n  - Beta"), "markdown nested list:\n{md}");
        let html = ExportFormat::Html.render(&d);
        assert!(html.contains("<nav class=\"ew-toc\">"), "html nav:\n{html}");
        assert!(html.contains("margin-left:18pt"), "level indent:\n{html}");
        Ok(())
    }

    #[test]
    fn markdown_tables_code_and_math_keep_their_text() -> Result<(), crate::CoreError> {
        let mut d = Document::new("x", "T", StyleSet::default_presets());
        let _ = d.push_paragraph("body", "intro")?;
        let t = d.insert_table_after(0, 2, 2, false);
        d.replace_table_cell_range(t, 0, 0..0, "H1")?;
        d.replace_table_cell_range(t, 1, 0..0, "H2")?;
        d.replace_table_cell_range(t, 2, 0..0, "a")?;
        d.replace_table_cell_range(t, 3, 0..0, "b")?;
        let _ = d.push_paragraph("body", "x a`b y")?;
        d.mutate_format_doc_range(DocPos::at(2, 2), DocPos::at(2, 5), |f| f.set(FormatFlag::InlineCode, true));
        d.insert_math_after(3, "cost = $5 and $x$", false);
        d.insert_image_after(4, crate::ImageBlock {
            asset_id: "trailing\\".into(),
            alt_text: "cap".into(),
            intrinsic: crate::ImageDimensions { width_px: 10, height_px: 10 },
            display_width_pt: 10.0,
            display_height_pt: 10.0,
            visual: Default::default(),
            align: Default::default(),
            crop: Default::default(),
            page_break_before: false,
            asset_bytes: Vec::new(),
            asset_format: String::new(),
        });

        let md = ExportFormat::Markdown.render(&d);
        assert!(md.contains("| H1 | H2 |\n| --- | --- |\n| a | b |"), "first row is the header, no phantom:\n{md}");
        assert!(md.contains("``a`b``"), "inline-code backtick preserved:\n{md}");
        assert!(md.contains("\\$5"), "math dollars escaped:\n{md}");
        assert!(md.contains("trailing%5C"), "destination backslash encoded:\n{md}");
        Ok(())
    }
}
