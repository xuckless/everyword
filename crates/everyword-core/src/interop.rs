//! Interoperability codecs beyond the text formats in [`crate::export`]: paginated PDF
//! export/import, Word `.docx` import/export (a stored ZIP of WordprocessingML), Google Docs
//! HTML import (the format Docs exports), and best-effort text extraction from Apple Pages
//! `.pages` bundles. Everything here is pure bytes-in/bytes-out: no filesystem, no network.
//!
//! Honest limits, by format: PDF text uses the built-in Type1 fonts (WinAnsi; characters
//! outside WinAnsi degrade to `?`), and PDF import reads text-showing operators only — real
//! files arrive as structured paragraphs via a heading heuristic, never layout-perfect.
//! `.pages` extraction recovers text strings from the IWA protobuf streams; styles, headers
//! and media are not reconstructed (that format is undocumented and version-shifting).

use std::collections::BTreeMap;
use std::io::Read as _;

use flate2::read::{DeflateDecoder, ZlibDecoder};

use crate::document::{
    BlockKind, ChecklistItem, CodeBlock, Document, HeaderFooter, ImageBlock,
    InlineRun,
};
use crate::image::{ImageDimensions, ImageVisualKind, sniff_image};
use crate::style::{ListKind, StyleId, StyleSet, TextAlign};
use crate::{CoreError, FormatFlag, TextFormat};

type InteropResult<T> = Result<T, CoreError>;

fn invalid(message: &'static str) -> CoreError {
    CoreError::InvalidDocument(message)
}

// ── ZIP (stored writing, central-directory reading) ─────────────────────────

fn crc32(bytes: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc = table[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

fn zip_store(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let crc = crc32(data);
        let offset = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&17u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method 0 = stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&17u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Hard cap on any single decompression (ZIP entry, PDF stream, Snappy block): a hostile
/// file claiming gigabytes must fail as corrupt input, never allocate its claim. 64 MiB is
/// far beyond any real document part this editor imports.
const MAX_DECODED_BYTES: u64 = 64 * 1024 * 1024;

/// Reads every entry of a ZIP from its central directory (stored and deflated entries).
fn zip_entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let Some(eocd) = bytes.windows(4).rposition(|w| w == b"PK\x05\x06") else {
        return Vec::new();
    };
    let u16le = |at: usize| -> Option<u16> { Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)) };
    let u32le = |at: usize| -> Option<u32> { Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)) };
    let (Some(count), Some(at)) = (u16le(eocd + 10), u32le(eocd + 16)) else {
        return Vec::new();
    };
    let mut at = at as usize;
    let mut out = Vec::new();
    let mut total_bytes: u64 = 0;
    for _ in 0..count {
        if bytes.get(at..at + 4) != Some(b"PK\x01\x02".as_slice()) {
            break;
        }
        let (Some(method), Some(comp_len), Some(name_len), Some(extra_len), Some(comment_len), Some(offset)) = (
            u16le(at + 10),
            u32le(at + 20),
            u16le(at + 28),
            u16le(at + 30),
            u16le(at + 32),
            u32le(at + 42),
        ) else {
            break;
        };
        let name_at = at + 46;
        let Some(name_end) = name_at.checked_add(name_len as usize) else { break };
        let Some(name_bytes) = bytes.get(name_at..name_end) else { break };
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        // Data follows the *local* header at `offset`, whose name/extra lengths may differ
        // from the central directory's; every sum is checked so a crafted directory cannot
        // wrap an offset past the buffer on 32-bit targets.
        let offset = offset as usize;
        let data_at = (|| {
            let (local_name, local_extra) = (u16le(offset + 26)?, u16le(offset + 28)?);
            offset
                .checked_add(30)?
                .checked_add(local_name as usize)?
                .checked_add(local_extra as usize)
        })();
        let raw = data_at
            .and_then(|start| {
                let end = start.checked_add(comp_len as usize)?;
                bytes.get(start..end)
            })
            .unwrap_or(&[]);
        let data = match method {
            0 if (raw.len() as u64) <= MAX_DECODED_BYTES => raw.to_vec(),
            8 => inflate(raw),
            _ => Vec::new(),
        };
        // Stop once the running total passes the cap: entries may share one compressed blob,
        // and the count alone does not bound the output.
        if total_bytes + data.len() as u64 > MAX_DECODED_BYTES * 2 {
            break;
        }
        total_bytes += data.len() as u64;
        out.push((name, data));
        at = name_end + extra_len as usize + comment_len as usize;
    }
    let _ = &mut at;
    out
}

/// Inflates with a hard output cap: reading through `take` means a decompression bomb stops
/// at the cap instead of growing to its claimed size. Overflow (or any decode error with no
/// output) yields empty, which callers already treat as a corrupt/absent part.
fn inflate(raw: &[u8]) -> Vec<u8> {
    fn try_read<R: std::io::Read>(reader: R) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        match reader.take(MAX_DECODED_BYTES + 1).read_to_end(&mut out) {
            Ok(_) if (out.len() as u64) <= MAX_DECODED_BYTES => Some(out),
            _ => None,
        }
    }
    // Zlib first (PDF FlateDecode); a failed/empty zlib pass falls through to raw deflate
    // (ZIP method 8), so a partial zlib decode cannot suppress the correct one.
    if let Some(out) = try_read(ZlibDecoder::new(raw))
        && !out.is_empty()
    {
        return out;
    }
    try_read(DeflateDecoder::new(raw)).unwrap_or_default()
}

fn zip_read<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> Option<&'a [u8]> {
    entries.iter().find(|(n, _)| n == name).map(|(_, d)| d.as_slice())
}

// ── XML helpers ──────────────────────────────────────────────────────────────

/// XML 1.0 forbids most C0 controls and U+FFFE/U+FFFF outright: Word rejects or repairs a
/// file containing them raw, so they are stripped on the way out (and never produced by
/// numeric character references on the way in).
fn xml_char_ok(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().filter(|&c| xml_char_ok(c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn xml_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let Some(end) = tail.find(';') else {
            out.push('&');
            break;
        };
        let entity = &tail[..end];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                let code = entity.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()));
                match code.and_then(char::from_u32) {
                    Some(c) if xml_char_ok(c) => out.push(c),
                    Some(_) => {} // forbidden numeric reference: drop it, keep the text clean
                    None => {
                        out.push('&');
                        out.push_str(entity);
                        out.push(';');
                    }
                }
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Value of `attr="…"` (either quote) inside one tag, XML-unescaped (the DOCX case).
fn attr_value(tag: &str, attr: &str) -> Option<String> {
    attr_value_decoded(tag, attr, xml_unescape)
}

/// [`attr_value`] with the caller's entity decoder: HTML attributes carry named entities
/// (`&eacute;`, `&copy;`) that the five-entity XML decoder would leave verbatim.
fn attr_value_decoded(tag: &str, attr: &str, decode: fn(&str) -> String) -> Option<String> {
    let key = format!("{attr}=\"");
    let key_sq = format!("{attr}='");
    for needle in [&key, &key_sq] {
        if let Some(at) = tag.find(needle.as_str()) {
            let from = at + needle.len();
            let quote = needle.as_bytes()[needle.len() - 1];
            let end = tag[from..].find(quote as char)?;
            return Some(decode(&tag[from..from + end]));
        }
    }
    None
}

/// `w:p` → `p`; `section` → `section`.
fn local_name(tag: &str) -> &str {
    tag.rsplit(':').next().unwrap_or(tag)
}

/// One lexical piece of XML/HTML: an opening/closing tag (name without brackets, and whether
/// it closes) or a text run.
enum Piece<'a> {
    Open(&'a str, &'a str), // (inside-of-tag, local name)
    Close(&'a str),
    Text(&'a str),
}

/// Byte index of the `>` ending the tag `rest` opens with, skipping `>` inside quoted
/// attribute values (`alt="5 > 3"`), or `None` when the tag never closes.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in rest.char_indices().skip(1) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(i),
            None => {}
        }
    }
    None
}

fn pieces(xml: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut rest = xml;
    while !rest.is_empty() {
        if rest.starts_with("<!--") {
            // Comments are skipped whole: a `>` inside one must not end it early and leak
            // the remainder into the document as text.
            match rest.find("-->") {
                Some(end) => rest = &rest[end + 3..],
                None => break,
            }
        } else if rest.starts_with('<') {
            // Every arm advances past the tag (or consumes the rest), so this always progresses.
            match tag_end(rest) {
                Some(gt) => {
                    let inside = &rest[1..gt];
                    if let Some(name) = inside.strip_prefix('/') {
                        out.push(Piece::Close(local_name(name.trim())));
                    } else if !inside.starts_with('!') && !inside.starts_with('?') {
                        // Self-closing (`<w:b/>`): an Open immediately followed by its Close,
                        // so consumers see the same event stream as paired tags.
                        let self_closing = inside.trim_end().ends_with('/');
                        let name = inside.split_whitespace().next().unwrap_or("");
                        let name = name.strip_suffix('/').unwrap_or(name);
                        out.push(Piece::Open(inside, local_name(name)));
                        if self_closing {
                            out.push(Piece::Close(local_name(name)));
                        }
                    }
                    rest = &rest[gt + 1..];
                }
                None => {
                    out.push(Piece::Text(rest));
                    break;
                }
            }
        } else {
            // Text runs to the next tag opener; a stray '>' inside text is just a character.
            match rest.find('<') {
                Some(lt) => {
                    out.push(Piece::Text(&rest[..lt]));
                    rest = &rest[lt..];
                }
                None => {
                    out.push(Piece::Text(rest));
                    break;
                }
            }
        }
    }
    out
}

/// Builds a document from collected block texts: first block becomes the title when it is a
/// heading-ish style, the rest keep their styles (unknown styles fall back to Body).
fn finish_document(id: String, mut blocks: Vec<(String, Vec<InlineRun>)>, header_footer: HeaderFooter) -> Document {
    if blocks.is_empty() {
        blocks.push(("body".to_string(), vec![InlineRun::plain("")]));
    }
    let title: String = blocks
        .iter()
        .find(|(style, _)| style == "title" || style == "heading-1")
        .map(|(_, runs)| runs.iter().map(|r| r.text.as_str()).collect::<String>())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "Imported Document".to_string());
    let mut doc = Document::new(id, title.clone(), StyleSet::default_presets());
    doc.header_footer = header_footer;
    for (style, runs) in blocks {
        let style = if doc.styles.get(&StyleId::new(&style)).is_some() { style } else { "body".to_string() };
        let _ = doc.push_paragraph(style, "");
        if let Some(last) = doc.blocks.last_mut()
            && let BlockKind::Paragraph { runs: slot, .. } = &mut last.kind
        {
            *slot = if runs.is_empty() { vec![InlineRun::plain("")] } else { runs };
        }
    }
    doc.normalize_styles();
    doc
}

fn plain_runs(text: &str) -> Vec<InlineRun> {
    vec![InlineRun::plain(text.to_string())]
}

fn runs_text(runs: &[InlineRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

// ── PDF export ───────────────────────────────────────────────────────────────

fn push_obj(objects: &mut Vec<Vec<u8>>, body: Vec<u8>) -> usize {
    objects.push(body);
    objects.len()
}

/// WinAnsi bytes 0x80..=0x9F: the punctuation block where WinAnsi and Latin-1 disagree
/// (Latin-1 has C1 controls there; WinAnsi has €, curly quotes, dashes…). `None` is a byte
/// WinAnsi leaves undefined. One table drives both directions: export escapes these chars
/// as octal bytes, import maps the bytes back instead of emitting control characters.
const WINANSI_HIGH: [Option<char>; 32] = [
    Some('€'), None, Some('‚'), Some('ƒ'), Some('„'), Some('…'), Some('†'), Some('‡'),
    Some('ˆ'), Some('‰'), Some('Š'), Some('‹'), Some('Œ'), None, Some('Ž'), None,
    None, Some('‘'), Some('’'), Some('“'), Some('”'), Some('•'), Some('–'), Some('—'),
    Some('˜'), Some('™'), Some('š'), Some('›'), Some('œ'), None, Some('ž'), Some('Ÿ'),
];

fn winansi_byte(c: char) -> Option<u8> {
    // ASCII + Latin-1 supplement agree in WinAnsi and Latin-1; only the 0x80..=0x9F block
    // needs the table.
    if (c as u32) <= 0xFF && !(0x80..=0x9F).contains(&(c as u32)) {
        return Some(c as u8);
    }
    WINANSI_HIGH
        .iter()
        .position(|&mapped| mapped == Some(c))
        .map(|i| 0x80 + i as u8)
}

fn pdf_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\n' | '\r' => out.push(' '),
            c if (32..=126).contains(&(c as u32)) => out.push(c),
            c => match winansi_byte(c) {
                Some(byte) => out.push_str(&format!("\\{:03o}", byte)),
                None => out.push('?'),
            },
        }
    }
    out
}

fn wrap_line(text: &str, max_chars: usize) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let max = max_chars.max(8);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_inclusive(' ') {
        if current.chars().count() + word.chars().count() > max && !current.trim().is_empty() {
            lines.push(current.trim_end().to_string());
            current = String::new();
        }
        for chunk in word.chars().collect::<Vec<_>>().chunks(max).map(|c| c.iter().collect::<String>()) {
            if current.chars().count() + chunk.chars().count() > max && !current.is_empty() {
                lines.push(current.trim_end().to_string());
                current = String::new();
            }
            current.push_str(&chunk);
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current.trim_end().to_string());
    }
    lines
}

struct PdfLine {
    text: String,
    font: usize,
    size: f32,
    x: f32,
    y: f32,
}

/// High-fidelity paginated PDF: one page per `Document` page flow (manual breaks honoured,
/// text wrapped to the column, headers/footers resolved with `{page}`/`{total}` per page).
pub fn export_pdf(doc: &Document) -> Vec<u8> {
    let page_w = doc.page_setup.width_pt;
    let page_h = doc.page_setup.height_pt;
    let margins = doc.page_setup.margins;
    let content_w = doc.page_setup.content_width_pt();
    let left = margins.left_pt;
    let body_top = page_h - margins.top_pt;
    let body_bottom = margins.bottom_pt;

    // Layout lines first (page numbers need the total), each tagged with its page index.
    let prefixes = doc.resolved_prefixes();
    let mut pages: Vec<Vec<PdfLine>> = vec![Vec::new()];
    let mut y = body_top;
    let new_page = |pages: &mut Vec<Vec<PdfLine>>, y: &mut f32| {
        pages.push(Vec::new());
        *y = body_top;
    };
    for (idx, block) in doc.blocks.iter().enumerate() {
        let style = doc.styles.get(&block.style);
        let size = style.map_or(11.0, |s| s.font_size_pt);
        let leading = size * style.map_or(1.35, |s| s.line_height).max(1.0);
        let is_code = matches!(block.kind, BlockKind::Code(_));
        let font = if is_code || style.map_or(0, |s| s.font_family.to_ascii_lowercase().matches("mono").count()) > 0 {
            3 // Courier
        } else if matches!(block.style.as_str(), "title" | "heading-1" | "heading-2" | "heading-3") {
            4 // Helvetica-Bold
        } else if matches!(block.kind, BlockKind::Math(_)) {
            5 // Times-Italic
        } else {
            2 // Times-Roman
        };
        let breaks = matches!(block.kind, BlockKind::Paragraph { page_break_before: true, .. })
            || matches!(block.kind, BlockKind::Image(ref img) if img.page_break_before);
        if breaks && (!pages.last().is_some_and(|p: &Vec<PdfLine>| p.is_empty())) {
            new_page(&mut pages, &mut y);
        }
        let raw_lines: Vec<String> = match &block.kind {
            BlockKind::Paragraph { .. } | BlockKind::Code(_) => {
                let text = format!("{}{}", prefixes[idx].clone().unwrap_or_default(), block.plain_text());
                text
                .split('\n')
                .map(str::to_string)
                .collect()
            }
            BlockKind::Checklist(list) => list
                .items
                .iter()
                .map(|item| format!("{} {}", if item.done { "[x]" } else { "[ ]" }, item.text))
                .collect(),
            BlockKind::Math(math) => vec![math.source.clone()],
            BlockKind::TableOfContents(toc) => doc
                .toc_entries(toc, &|_| None)
                .iter()
                .map(|e| format!("{}{}", "  ".repeat(usize::from(e.level.saturating_sub(1))), e.text))
                .collect(),
            BlockKind::Table(table) => (0..table.rows)
                .map(|r| (0..table.cols).map(|c| table.cell_text(r * table.cols + c).replace('\n', " ")).collect::<Vec<_>>().join("  "))
                .collect(),
            BlockKind::Image(img) => vec![format!("[image: {}]", img.alt_text)],
            BlockKind::Divider => vec!["-".repeat(24)],
        };
        let char_w = size * if is_code { 0.6 } else { 0.5 };
        let max_chars = (content_w / char_w.max(1.0)).floor() as usize;
        let align_right = matches!(block.style.as_str(), "title");
        for raw in &raw_lines {
            for line in wrap_line(raw, max_chars) {
                let line_size = if is_code { size.min(10.0) } else { size };
                let line_h = leading.max(line_size * 1.2);
                if y - line_h < body_bottom && !pages.last().is_some_and(|p: &Vec<PdfLine>| p.is_empty()) {
                    new_page(&mut pages, &mut y);
                }
                y -= line_h;
                let text_w = line.chars().count() as f32 * char_w;
                let x = if align_right { left + (content_w - text_w).max(0.0) } else { left };
                if let Some(page) = pages.last_mut() {
                    page.push(PdfLine { text: line, font, size: line_size, x, y });
                }
            }
        }
        y -= size * 0.6;
    }

    let total = pages.len().max(1);
    let mut objects: Vec<Vec<u8>> = Vec::new();
    // Object map (1-based): 1 catalog, 2 pages, 3 Times-Roman, 4 Courier, 5 Helvetica-Bold,
    // 6 Times-Italic; page contents follow. `font_name` maps line font ids onto these.
    push_obj(&mut objects, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    push_obj(&mut objects, Vec::new()); // 2: pages, filled once page ids are known
    push_obj(&mut objects, b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>".to_vec());
    push_obj(&mut objects, b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_vec());
    push_obj(&mut objects, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_vec());
    push_obj(&mut objects, b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Italic >>".to_vec());
    let font_name = |n: usize| match n {
        3 => "F2",
        4 => "F3",
        5 => "F4",
        _ => "F1",
    };
    let mut page_objs = Vec::new();
    for (page_idx, lines) in pages.iter().enumerate() {
        let mut content = String::new();
        let draw = |text: &str, font: usize, size: f32, x: f32, yy: f32, content: &mut String| {
            content.push_str(&format!(
                "BT /{} {} Tf 1 0 0 1 {} {} Tm ({}) Tj ET\n",
                font_name(font),
                size.round(),
                x.round(),
                yy.round(),
                pdf_escape(text)
            ));
        };
        let header = doc.header_footer.header.resolved_cells(page_idx + 1, total, &doc.title);
        let footer = doc.header_footer.footer.resolved_cells(page_idx + 1, total, &doc.title);
        let band_y = [page_h - margins.top_pt * 0.55, margins.bottom_pt * 0.55];
        for (band, by) in [(&header, band_y[0]), (&footer, band_y[1])] {
            for (slot, cell) in band.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                let cw = cell.chars().count() as f32 * 4.5;
                let x = match slot {
                    0 => left,
                    1 => left + (content_w - cw) / 2.0,
                    _ => left + content_w - cw,
                };
                draw(cell, 2, 9.0, x, by, &mut content);
            }
        }
        for line in lines {
            draw(&line.text, line.font, line.size, line.x, line.y, &mut content);
        }
        let content_obj = objects.len() + 1;
        let page_obj = content_obj + 1;
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend_from_slice(content.as_bytes());
        stream.extend_from_slice(b"\nendstream");
        push_obj(&mut objects, stream);
        push_obj(
            &mut objects,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> >> /Contents {} 0 R >>",
                page_w.round() as i32,
                page_h.round() as i32,
                content_obj
            )
            .into_bytes(),
        );
        page_objs.push(page_obj);
    }
    let kids: Vec<String> = page_objs.iter().map(|p| format!("{p} 0 R")).collect();
    if let Some(slot) = objects.get_mut(1) {
        *slot = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), page_objs.len()).into_bytes();
    }

    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes(),
    );
    pdf
}

// ── PDF import ───────────────────────────────────────────────────────────────

fn pdf_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(rel) = bytes[at..].windows(6).position(|w| w == b"stream") {
        let start = at + rel;
        let data_at = start + 6 + if bytes.get(start + 6) == Some(&b'\r') { 2 } else { 1 };
        // A file truncated right after `stream` has no data region at all: stop, don't slice.
        let Some(data) = bytes.get(data_at..) else { break };
        let Some(end_rel) = data.windows(9).position(|w| w == b"endstream") else {
            break;
        };
        let dict_at = bytes[..start].windows(1).count().saturating_sub(600);
        let dict = &bytes[dict_at..start];
        let raw = &bytes[data_at..data_at + end_rel];
        // Strip at most the one EOL separator before `endstream`: compressed bytes may
        // legitimately end in 0x0A/0x0D, and eating those corrupts the zlib trailer.
        let trimmed: &[u8] = if raw.ends_with(b"\r\n") {
            &raw[..raw.len() - 2]
        } else if matches!(raw.last(), Some(b'\n' | b'\r')) {
            &raw[..raw.len() - 1]
        } else {
            raw
        };
        if dict.windows(11).any(|w| w == b"FlateDecode") {
            let decoded = inflate(trimmed);
            if !decoded.is_empty() {
                out.push(decoded);
            }
        } else {
            out.push(trimmed.to_vec());
        }
        at = data_at + end_rel + 9;
    }
    out
}

/// Decodes one PDF literal string starting after `(`: escapes resolved, nesting balanced.
fn pdf_literal(content: &[u8], mut i: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut depth = 1i32;
    while i < content.len() {
        let b = content[i];
        i += 1;
        match b {
            b'\\' => {
                if i >= content.len() {
                    break;
                }
                let e = content[i];
                i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'(' | b')' | b'\\' => out.push(e),
                    b'0'..=b'7' => {
                        let mut val = u32::from(e - b'0');
                        for _ in 0..2 {
                            if i < content.len() && (b'0'..=b'7').contains(&content[i]) {
                                val = val * 8 + u32::from(content[i] - b'0');
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        out.push(val as u8);
                    }
                    b'\n' => {}
                    b'\r' => {
                        if i < content.len() && content[i] == b'\n' {
                            i += 1;
                        }
                    }
                    other => out.push(other),
                }
            }
            b'(' => {
                depth += 1;
                out.push(b);
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                out.push(b);
            }
            b => out.push(b),
        }
    }
    (out, i)
}

fn pdf_hex(content: &[u8], mut i: usize) -> (Vec<u8>, usize) {
    let mut nibbles: Vec<u8> = Vec::new();
    while i < content.len() && content[i] != b'>' {
        let c = content[i] as char;
        if let Some(v) = c.to_digit(16) {
            nibbles.push(v as u8);
        }
        i += 1;
    }
    let mut out = Vec::new();
    for pair in nibbles.chunks(2) {
        out.push((pair[0] << 4) | pair.get(1).copied().unwrap_or(0));
    }
    (out, i + 1)
}

fn pdf_text_bytes(raw: &[u8]) -> String {
    if raw.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = raw[2..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    raw.iter()
        .map(|&b| match b {
            0x80..=0x9F => WINANSI_HIGH[(b - 0x80) as usize].unwrap_or(b as char),
            _ => b as char,
        })
        .collect()
}

/// Text lines of one content stream: `Tj`/`TJ` shows append to the current line,
/// `Td`/`TD`/`T*` with vertical movement and `ET` start a new one.
fn pdf_stream_lines(content: &[u8]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut i = 0usize;
    let mut pending: Vec<String> = Vec::new();
    // Numeric operands seen since the last operator: `Td`/`TD` read their tx/ty from here.
    let mut operands: Vec<f32> = Vec::new();
    while i < content.len() {
        match content[i] {
            b'(' => {
                let (raw, next) = pdf_literal(content, i + 1);
                pending.push(pdf_text_bytes(&raw));
                i = next;
            }
            b'<' if content.get(i + 1) != Some(&b'<') => {
                let (raw, next) = pdf_hex(content, i + 1);
                pending.push(pdf_text_bytes(&raw));
                i = next;
            }
            b'[' => {
                // Array operand of TJ: collect its strings, numbers are kerning noise.
                i += 1;
                while i < content.len() && content[i] != b']' {
                    if content[i] == b'(' {
                        let (raw, next) = pdf_literal(content, i + 1);
                        pending.push(pdf_text_bytes(&raw));
                        i = next;
                    } else if content[i] == b'<' {
                        let (raw, next) = pdf_hex(content, i + 1);
                        pending.push(pdf_text_bytes(&raw));
                        i = next;
                    } else {
                        i += 1;
                    }
                }
                i += 1;
            }
            b if b.is_ascii_alphabetic() || b == b'*' || b == b'\'' || b == b'"' => {
                let start = i;
                while i < content.len() && (content[i].is_ascii_alphabetic() || content[i] == b'*' || content[i] == b'\'' || content[i] == b'"') {
                    i += 1;
                }
                let op = &content[start..i];
                match op {
                    b"Tj" | b"TJ" | b"'" | b"\"" => {
                        for s in pending.drain(..) {
                            current.push_str(&s);
                        }
                    }
                    b"Td" | b"TD" => {
                        // New line only on real vertical movement: horizontal Td also
                        // separates header/footer columns sharing a baseline — treat any
                        // Td gap as a line break would shred those; a zero ty keeps the
                        // line (with a space for the horizontal hop).
                        let tx = operands.first().copied().unwrap_or(0.0);
                        let ty = operands.get(1).copied().unwrap_or(0.0);
                        if ty != 0.0 {
                            if !current.is_empty() {
                                lines.push(std::mem::take(&mut current));
                            }
                        } else if tx != 0.0 && !current.is_empty() && !current.ends_with(char::is_whitespace) {
                            current.push(' ');
                        }
                        pending.clear();
                    }
                    b"T*" => {
                        if !current.is_empty() {
                            lines.push(std::mem::take(&mut current));
                        }
                    }
                    b"ET" => {
                        if !current.is_empty() {
                            lines.push(std::mem::take(&mut current));
                        }
                        pending.clear();
                    }
                    _ => pending.clear(),
                }
                operands.clear();
            }
            b'0'..=b'9' | b'-' | b'+' | b'.' => {
                let start = i;
                if matches!(content[i], b'-' | b'+') {
                    i += 1;
                }
                while i < content.len() && (content[i].is_ascii_digit() || content[i] == b'.') {
                    i += 1;
                }
                if let Ok(text) = std::str::from_utf8(&content[start..i])
                    && let Ok(value) = text.parse::<f32>()
                {
                    operands.push(value);
                }
            }
            _ => i += 1,
        }
    }
    if !current.trim().is_empty() {
        lines.push(current);
    }
    lines.into_iter().map(|l| l.trim_end().to_string()).collect()
}

fn is_heading_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || t.len() > 90 {
        return false;
    }
    let numbered = t.split_whitespace().next().is_some_and(|first| {
        !first.is_empty()
            && first.chars().all(|c| c.is_ascii_digit() || c == '.')
            && first.chars().any(|c| c.is_ascii_digit())
    });
    let chapter = t.to_ascii_lowercase().starts_with("chapter ");
    let caps = t.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 4
        && t.chars().filter(|c| c.is_ascii_uppercase()).count() * 10
            >= t.chars().filter(|c| c.is_ascii_alphabetic()).count() * 9;
    (numbered || chapter || caps) && !t.ends_with(['.', ',', ';', ':'])
}

/// Imports a text-based PDF into structured blocks: heading-looking lines become
/// `Heading 1`, wrapped lines rejoin their paragraph, everything else is Body.
pub fn import_pdf(bytes: &[u8], id: impl Into<String>) -> InteropResult<Document> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(invalid("Not a PDF file"));
    }
    let mut lines: Vec<String> = Vec::new();
    for stream in pdf_streams(bytes) {
        for line in pdf_stream_lines(&stream) {
            if !line.trim().is_empty() {
                lines.push(line);
            }
        }
    }
    if lines.iter().all(|l| l.trim().is_empty()) {
        return Err(invalid("No embedded text found in this PDF (scanned/image PDFs need OCR, which is not included)"));
    }
    let mut blocks: Vec<(String, Vec<InlineRun>)> = Vec::new();
    for line in lines {
        let trimmed = line.trim().to_string();
        if is_heading_line(&trimmed) {
            blocks.push(("heading-1".to_string(), plain_runs(&trimmed)));
        } else if let Some((style, runs)) = blocks.last_mut()
            && style == "body"
            && runs_text(runs).ends_with(|c: char| !matches!(c, '.' | '!' | '?' | ':' | ';' | '"' | ')'))
            && trimmed.chars().next().is_some_and(|c| c.is_lowercase() || c.is_ascii_digit())
        {
            if let Some(r) = runs.last_mut() {
                r.text.push(' ');
                r.text.push_str(&trimmed);
            }
        } else {
            blocks.push(("body".to_string(), plain_runs(&trimmed)));
        }
    }
    Ok(finish_document(id.into(), blocks, HeaderFooter::default()))
}

// ── DOCX export ──────────────────────────────────────────────────────────────

const DOCX_NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
    xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";

fn docx_run(text: &str, format: &TextFormat, mono: bool, links: &BTreeMap<String, String>) -> String {
    let mut props = String::new();
    let family = format.font_family.as_deref().filter(|f| !f.is_empty());
    if mono || format.has(FormatFlag::InlineCode) {
        props.push_str("<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/>");
    } else if let Some(family) = family {
        props.push_str(&format!(
            "<w:rFonts w:ascii=\"{}\" w:hAnsi=\"{}\"/>",
            xml_escape(family),
            xml_escape(family)
        ));
    }
    if format.has(FormatFlag::Bold) {
        props.push_str("<w:b/>");
    }
    if format.has(FormatFlag::Italic) {
        props.push_str("<w:i/>");
    }
    if format.has(FormatFlag::Underline) {
        props.push_str("<w:u w:val=\"single\"/>");
    }
    if format.has(FormatFlag::Strikethrough) {
        props.push_str("<w:strike/>");
    }
    if let Some(size) = format.font_size_pt.filter(|s| s.is_finite() && *s > 0.0) {
        // Word's half-points, the unit `w:sz` counts.
        let half = (size * 2.0).round().max(1.0) as u32;
        props.push_str(&format!("<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>"));
    }
    if let Some(rgb) = format.text_rgb {
        props.push_str(&format!("<w:color w:val=\"{rgb:06X}\"/>"));
    }
    if let Some(rgb) = format.highlight_rgb {
        // Arbitrary marker colours are not Word highlights; shading reproduces the exact fill.
        props.push_str(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{rgb:06X}\"/>"));
    }
    let preserved = if text.starts_with(' ') || text.ends_with(' ') { " xml:space=\"preserve\"" } else { "" };
    let run = format!(
        "<w:r>{}<w:t{preserved}>{}</w:t></w:r>",
        if props.is_empty() { String::new() } else { format!("<w:rPr>{props}</w:rPr>") },
        xml_escape(text)
    );
    match format.link.as_ref().and_then(|href| links.get(href)) {
        Some(rid) => format!("<w:hyperlink r:id=\"{rid}\">{run}</w:hyperlink>"),
        None => run,
    }
}

fn docx_paragraph(style_id: Option<&str>, jc: Option<&str>, break_before: bool, body: String) -> String {
    let mut ppr = String::new();
    if let Some(style) = style_id {
        ppr.push_str(&format!("<w:pStyle w:val=\"{style}\"/>"));
    }
    if break_before {
        ppr.push_str("<w:pageBreakBefore/>");
    }
    if let Some(jc) = jc {
        ppr.push_str(&format!("<w:jc w:val=\"{jc}\"/>"));
    }
    let ppr = if ppr.is_empty() { String::new() } else { format!("<w:pPr>{ppr}</w:pPr>") };
    format!("<w:p>{ppr}{body}</w:p>")
}

fn docx_style_for(block_style: &str) -> Option<&'static str> {
    match block_style {
        "title" => Some("Title"),
        "heading-1" => Some("Heading1"),
        "heading-2" => Some("Heading2"),
        "heading-3" => Some("Heading3"),
        "quote" => Some("Quote"),
        _ => None,
    }
}

fn docx_band_cells_xml(cells: &[String; 3]) -> String {
    // `{page}`/`{total}` become real PAGE/NUMPAGES fields inside the cell paragraph;
    // surrounding text stays literal runs in the same paragraph.
    let no_links: BTreeMap<String, String> = BTreeMap::new();
    let cell = |text: &str| {
        let mut runs = String::new();
        let mut rest = text;
        loop {
            let page_at = rest.find("{page}");
            let total_at = rest.find("{total}");
            let (at, token, instr) = match (page_at, total_at) {
                (Some(a), Some(b)) if a <= b => (a, "{page}", " PAGE "),
                (Some(a), None) => (a, "{page}", " PAGE "),
                (None, Some(b)) => (b, "{total}", " NUMPAGES "),
                (Some(a), Some(_)) => (a, "{page}", " PAGE "),
                (None, None) => {
                    runs.push_str(&docx_run(rest, &TextFormat::default(), false, &no_links));
                    break;
                }
            };
            let _ = instr;
            let instr_text = if token == "{page}" { " PAGE " } else { " NUMPAGES " };
            runs.push_str(&docx_run(&rest[..at], &TextFormat::default(), false, &no_links));
            runs.push_str(&format!(
                "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\">{instr_text}</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
            ));
            rest = &rest[at + token.len()..];
        }
        docx_paragraph(None, None, false, runs)
    };
    let tcs: Vec<String> = cells.iter().map(|c| format!("<w:tc>{}</w:tc>", cell(c))).collect();
    format!(
        "<w:tbl><w:tblPr><w:tblBorders><w:top w:val=\"nil\"/><w:left w:val=\"nil\"/><w:bottom w:val=\"nil\"/><w:right w:val=\"nil\"/><w:insideH w:val=\"nil\"/><w:insideV w:val=\"nil\"/></w:tblBorders></w:tblPr><w:tr>{}</w:tr></w:tbl>",
        tcs.join("")
    )
}

/// Word `.docx` export: styles, headings, header/footer bands (real PAGE fields), code
/// blocks (monospace, shaded), tables, checklists, and embedded real images.
pub fn export_docx(doc: &Document) -> Vec<u8> {
    // Hyperlink targets get relationship ids in first-use order (media owns rId10+).
    let mut links: BTreeMap<String, String> = BTreeMap::new();
    for block in &doc.blocks {
        if let BlockKind::Paragraph { runs, .. } = &block.kind {
            for run in runs {
                if let Some(href) = &run.format.link {
                    let n = links.len() + 1;
                    links.entry(href.clone()).or_insert_with(|| format!("rIdL{n}"));
                }
            }
        }
    }
    let mut media: Vec<(String, String, Vec<u8>)> = Vec::new(); // (rel id, part name, bytes)
    let mut body = String::new();
    let prefixes = doc.resolved_prefixes();
    for (idx, block) in doc.blocks.iter().enumerate() {
        match &block.kind {
            BlockKind::Paragraph { runs, .. } => {
                let align = match doc.effective_align(idx) {
                    TextAlign::Center => Some("center"),
                    TextAlign::Right => Some("right"),
                    TextAlign::Justify => Some("both"),
                    TextAlign::Left => None,
                };
                // Auto-numbering and list markers are computed text in everyword, not Word list
                // definitions: bake the marker into the paragraph so `Q1.`/`1.` survive export.
                let number_is_bold = doc.styles.get(&block.style).is_some_and(|s| s.numbering.is_some());
                let marker = prefixes[idx].as_ref().map_or_else(String::new, |prefix| {
                    docx_run(prefix, &TextFormat { bold: number_is_bold, ..Default::default() }, false, &links)
                });
                let runs_xml: String = runs.iter().map(|r| docx_run(&r.text, &r.format, false, &links)).collect();
                let break_before = matches!(block.kind, BlockKind::Paragraph { page_break_before: true, .. });
                body.push_str(&docx_paragraph(
                    docx_style_for(block.style.as_str()),
                    align,
                    break_before,
                    format!("{marker}{runs_xml}"),
                ));
            }
            BlockKind::Code(code) => {
                for line in code.source.split('\n') {
                    body.push_str(&docx_paragraph(Some("Code"), None, false, docx_run(line, &TextFormat::default(), true, &links)));
                }
                if code.source.is_empty() {
                    body.push_str(&docx_paragraph(Some("Code"), None, false, String::new()));
                }
            }
            BlockKind::Table(table) => {
                let mut rows = String::new();
                for r in 0..table.rows {
                    let is_header = r == 0 && table.header_row;
                    let mut cells = String::new();
                    for c in 0..table.cols {
                        let text = table.cell_text(r * table.cols + c);
                        let format = TextFormat { bold: is_header, ..Default::default() };
                        let paras: String = text
                            .split('\n')
                            .map(|l| docx_paragraph(None, None, false, docx_run(l, &format, false, &links)))
                            .collect();
                        cells.push_str(&format!("<w:tc>{paras}</w:tc>"));
                    }
                    // A real Word header row repeats on every page of a long table.
                    let tr_pr = if is_header { "<w:trPr><w:tblHeader/></w:trPr>" } else { "" };
                    rows.push_str(&format!("<w:tr>{tr_pr}{cells}</w:tr>"));
                }
                body.push_str(&format!(
                    "<w:tbl><w:tblPr><w:tblBorders>{}</w:tblBorders></w:tblPr>{rows}</w:tbl>",
                    "<w:top w:val=\"single\" w:sz=\"4\"/><w:left w:val=\"single\" w:sz=\"4\"/><w:bottom w:val=\"single\" w:sz=\"4\"/><w:right w:val=\"single\" w:sz=\"4\"/><w:insideH w:val=\"single\" w:sz=\"4\"/><w:insideV w:val=\"single\" w:sz=\"4\"/>"
                ));
            }
            BlockKind::Image(img) => {
                if !img.asset_bytes.is_empty() {
                    // The format reaches a part name and a Content_Types Override: whitelist it
                    // (as `image_mime` does) so a crafted value cannot break out of the XML.
                    let ext = match img.asset_format.as_str() {
                        "jpeg" | "jpg" | "gif" | "bmp" | "webp" => img.asset_format.as_str(),
                        _ => "png",
                    };
                    let part = format!("word/media/image{}.{ext}", media.len() + 1);
                    let rid = format!("rId{}", media.len() + 10);
                    media.push((rid.clone(), part, img.asset_bytes.clone()));
                    let cx = (img.display_width_pt * 12700.0) as i64;
                    let cy = (img.display_height_pt * 12700.0) as i64;
                    // docPr ids must be unique per drawing; Word may reject duplicates.
                    let doc_pr_id = media.len();
                    let drawing = format!(
                        "<w:r><w:drawing><wp:inline><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{doc_pr_id}\" name=\"Image\" descr=\"{}\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:blipFill><a:blip r:embed=\"{rid}\"/></pic:blipFill><pic:spPr><a:xfrm><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
                        xml_escape(&img.alt_text)
                    );
                    body.push_str(&docx_paragraph(None, None, img.page_break_before, drawing));
                } else {
                    body.push_str(&docx_paragraph(None, None, img.page_break_before, docx_run(&img.alt_text, &TextFormat { italic: true, ..Default::default() }, false, &links)));
                }
            }
            BlockKind::Divider => {
                body.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\"/></w:pBdr></w:pPr></w:p>");
            }
            BlockKind::Checklist(list) => {
                for item in &list.items {
                    let text = format!("{} {}", if item.done { "☑" } else { "☐" }, item.text);
                    let format = TextFormat { strikethrough: item.done, ..Default::default() };
                    body.push_str(&docx_paragraph(None, None, false, docx_run(&text, &format, false, &links)));
                }
            }
            BlockKind::Math(math) => {
                body.push_str(&docx_paragraph(None, Some("center"), false, docx_run(&math.source, &TextFormat { italic: math.display, ..Default::default() }, false, &links)));
            }
            BlockKind::TableOfContents(toc) => {
                // A real TOC field (Word refreshes it); the cached paragraphs carry the
                // entries as they stand, styled TOC1-3.
                let cached: String = doc
                    .toc_entries(toc, &|_| None)
                    .iter()
                    .map(|e| {
                        let style = match e.level {
                            1 => "TOC1",
                            2 => "TOC2",
                            _ => "TOC3",
                        };
                        docx_paragraph(Some(style), None, false, docx_run(&e.text, &TextFormat::default(), false, &links))
                    })
                    .collect();
                body.push_str(&format!(
                    "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> TOC \\o \"1-{}\" \\h \\z </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>{cached}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>",
                    toc.max_level.clamp(1, 3)
                ));
            }
        }
    }
    // Bands keep their tokens: {page}/{total} become fields, {title} resolves now.
    let band_with_tokens = |band: &crate::document::ThreeColumnBand| -> [String; 3] {
        [band.left.clone(), band.center.clone(), band.right.clone()].map(|c| c.replace("{title}", &doc.title))
    };
    let header_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:hdr {DOCX_NS}>{}</w:hdr>",
        docx_band_cells_xml(&band_with_tokens(&doc.header_footer.header))
    );
    let footer_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:ftr {DOCX_NS}>{}</w:ftr>",
        docx_band_cells_xml(&band_with_tokens(&doc.header_footer.footer))
    );
    let document_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:document {DOCX_NS}><w:body>{body}<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rId2\"/><w:footerReference w:type=\"default\" r:id=\"rId3\"/></w:sectPr></w:body></w:document>"
    );
    let styles_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:styles {DOCX_NS}>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Title\"><w:name w:val=\"Title\"/><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"44\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:rPr><w:b/><w:sz w:val=\"32\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:rPr><w:b/><w:sz w:val=\"26\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Heading3\"><w:name w:val=\"heading 3\"/><w:rPr><w:b/><w:sz w:val=\"22\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:rPr><w:i/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/><w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"TOC1\"><w:name w:val=\"toc 1\"/></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"TOC2\"><w:name w:val=\"toc 2\"/><w:pPr><w:ind w:left=\"360\"/></w:pPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"TOC3\"><w:name w:val=\"toc 3\"/><w:pPr><w:ind w:left=\"720\"/></w:pPr></w:style>\
         </w:styles>"
    );
    let mut rels = String::from(
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
    );
    rels.push_str("<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header1.xml\"/>");
    rels.push_str("<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer\" Target=\"footer1.xml\"/>");
    let mut content_types = String::from(
        "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    );
    for (style, part) in [
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml", "word/document.xml"),
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml", "word/styles.xml"),
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml", "word/header1.xml"),
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml", "word/footer1.xml"),
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.core-properties+xml", "docProps/core.xml"),
    ] {
        content_types.push_str(&format!("<Override PartName=\"/{part}\" ContentType=\"{style}\"/>"));
    }
    for (rid, part, _) in &media {
        let ext = part.rsplit('.').next().unwrap_or("png");
        let ctype = match ext {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "webp" => "image/webp",
            _ => "image/png",
        };
        content_types.push_str(&format!("<Override PartName=\"/{part}\" ContentType=\"{ctype}\"/>"));
        rels.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"{}\"/>",
            part.strip_prefix("word/").unwrap_or(part)
        ));
    }
    for (href, rid) in &links {
        rels.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
            xml_escape(href)
        ));
    }
    let core_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        xml_escape(&doc.title)
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".to_string(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">{content_types}</Types>").into_bytes()),
        ("_rels/.rels".to_string(), b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>".to_vec()),
        ("word/document.xml".to_string(), document_xml.into_bytes()),
        ("word/styles.xml".to_string(), styles_xml.into_bytes()),
        ("word/header1.xml".to_string(), header_xml.into_bytes()),
        ("word/footer1.xml".to_string(), footer_xml.into_bytes()),
        ("word/_rels/document.xml.rels".to_string(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>").into_bytes()),
        ("docProps/core.xml".to_string(), core_xml.into_bytes()),
    ];
    for (_, part, bytes) in media {
        entries.push((part, bytes));
    }
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
    zip_store(&refs)
}

// ── DOCX import ──────────────────────────────────────────────────────────────

struct DocxPara {
    style: Option<String>,
    runs: Vec<InlineRun>,
    embeds: Vec<String>,
    /// Drawing alternate text (`wp:docPr descr`), the caption travels with the figure.
    alt: Option<String>,
    page_break_before: bool,
    /// A Word list item's marker kind and indent level, from `w:numPr` + `numbering.xml`.
    list: Option<ListKind>,
    indent: u8,
}

/// Word writes colours as `RRGGBB` (sometimes `auto`); anything unparseable is left unset.
fn docx_rgb(value: &str) -> Option<u32> {
    let hex = value.trim().trim_start_matches('#');
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

/// A Word boolean property is on unless it says `0`/`false`/`off`/`none`.
fn docx_on(tag: &str) -> bool {
    attr_value(tag, "w:val")
        .or_else(|| attr_value(tag, "val"))
        .is_none_or(|value| !matches!(value.as_str(), "0" | "false" | "off" | "none"))
}

fn docx_style_map(id: &str) -> &'static str {
    match id.to_ascii_lowercase().as_str() {
        "title" => "title",
        "heading1" | "heading 1" | "heading" => "heading-1",
        "heading2" | "heading 2" => "heading-2",
        "heading3" | "heading 3" => "heading-3",
        "quote" | "intensequote" | "intense quote" => "quote",
        "code" => "code",
        _ => "body",
    }
}

/// Parses WordprocessingML body into paragraphs and tables (a small tag walker; text in
/// `w:t`, breaks in `w:br`, bold/italic/underline/strike/mono from `w:rPr`).
enum DocxBlock {
    Para(DocxPara),
    /// Rows of cell texts, plus whether the first row carried `w:tblHeader`.
    Table(Vec<Vec<String>>, bool),
}

/// `word/numbering.xml` → each `numId`'s level-0 marker kind. Word stores the marker format in
/// an abstract definition referenced by the paragraph's `numId`; both indirections are read here.
fn docx_list_map(xml: &str) -> BTreeMap<String, ListKind> {
    let mut abstract_formats: BTreeMap<String, ListKind> = BTreeMap::new();
    let mut num_abstract: BTreeMap<String, String> = BTreeMap::new();
    let mut abstract_id: Option<String> = None;
    let mut at_level_zero = false;
    let mut num_id: Option<String> = None;
    for piece in pieces(xml) {
        match piece {
            Piece::Open(inside, name) => match name {
                "abstractNum" => {
                    abstract_id = attr_value(inside, "w:abstractNumId").or_else(|| attr_value(inside, "abstractNumId"));
                }
                "lvl" => {
                    at_level_zero = attr_value(inside, "w:ilvl")
                        .or_else(|| attr_value(inside, "ilvl"))
                        .is_none_or(|level| level == "0");
                }
                "numFmt" if at_level_zero => {
                    if let Some(id) = &abstract_id {
                        let format = attr_value(inside, "w:val")
                            .or_else(|| attr_value(inside, "val"))
                            .unwrap_or_default();
                        let kind = match format.as_str() {
                            "bullet" => ListKind::Bullet,
                            "lowerLetter" | "lowerAlpha" => ListKind::LowerAlpha,
                            _ => ListKind::Decimal,
                        };
                        abstract_formats.insert(id.clone(), kind);
                    }
                }
                "num" => {
                    num_id = attr_value(inside, "w:numId").or_else(|| attr_value(inside, "numId"));
                }
                "abstractNumId" => {
                    if let (Some(num), Some(abstract_id)) = (
                        &num_id,
                        attr_value(inside, "w:val").or_else(|| attr_value(inside, "val")),
                    ) {
                        num_abstract.insert(num.clone(), abstract_id);
                    }
                }
                _ => {}
            },
            Piece::Close(name) => match name {
                "abstractNum" => abstract_id = None,
                "lvl" => at_level_zero = false,
                "num" => num_id = None,
                _ => {}
            },
            Piece::Text(_) => {}
        }
    }
    num_abstract
        .into_iter()
        .map(|(num, abstract_id)| {
            let kind = abstract_formats.get(&abstract_id).copied().unwrap_or(ListKind::Bullet);
            (num, kind)
        })
        .collect()
}

fn docx_parse_blocks(xml: &str, lists: &BTreeMap<String, ListKind>, rels: &BTreeMap<String, String>) -> Vec<DocxBlock> {
    let mut blocks: Vec<DocxBlock> = Vec::new();
    let mut para: Option<DocxPara> = None;
    let mut run_fmt = TextFormat::default();
    let mut in_rpr = false;
    // Table/row/cell are stacks: Word nests tables inside cells legitimately, and a single
    // slot per level would overwrite (lose) the outer table.
    let mut tables: Vec<Vec<Vec<String>>> = Vec::new();
    let mut header_rows: Vec<bool> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cells: Vec<Vec<String>> = Vec::new();
    // Grid columns the open cell spans (w:gridSpan), parallel to `cells`.
    let mut cell_spans: Vec<usize> = Vec::new();
    // Depth inside w:instrText / w:delText: field instructions and tracked deletions are not
    // document text and must never import as literal runs.
    let mut suppress = 0usize;
    // Open w:hyperlink elements, innermost last: resolved target or None.
    let mut link_stack: Vec<Option<String>> = Vec::new();
    // A <w:br w:type="page"/> ends its paragraph: the break is owed to the next one.
    let mut break_before_next = false;
    for piece in pieces(xml) {
        match piece {
            Piece::Open(inside, name) => {
                match name {
                    "p" => {
                        para = Some(DocxPara {
                            style: None,
                            runs: Vec::new(),
                            embeds: Vec::new(),
                            alt: None,
                            page_break_before: std::mem::take(&mut break_before_next),
                            list: None,
                            indent: 0,
                        });
                        run_fmt = TextFormat::default();
                    }
                    "numId" => {
                        if let Some(p) = &mut para {
                            let id = attr_value(inside, "w:val").or_else(|| attr_value(inside, "val"));
                            // `numId` 0 removes numbering at this level; otherwise the map names
                            // the marker kind (an unknown id still reads as a bulleted list).
                            p.list = match id.as_deref() {
                                Some("0") | None => None,
                                Some(id) => Some(lists.get(id).copied().unwrap_or(ListKind::Bullet)),
                            };
                        }
                    }
                    "ilvl" => {
                        if let Some(p) = &mut para {
                            p.indent = attr_value(inside, "w:val")
                                .or_else(|| attr_value(inside, "val"))
                                .and_then(|level| level.parse::<u8>().ok())
                                .unwrap_or(0)
                                .min(6);
                        }
                    }
                    "pStyle" => {
                        if let Some(p) = &mut para {
                            p.style = attr_value(inside, "w:val").or_else(|| attr_value(inside, "val"));
                        }
                    }
                    "pageBreakBefore" => {
                        if let Some(p) = &mut para {
                            p.page_break_before = true;
                        }
                    }
                    "r" => run_fmt = TextFormat::default(),
                    "rPr" => in_rpr = true,
                    "b" if in_rpr => run_fmt.bold = docx_on(inside),
                    "i" if in_rpr => run_fmt.italic = docx_on(inside),
                    "u" if in_rpr => run_fmt.underline = docx_on(inside),
                    "strike" if in_rpr => run_fmt.strikethrough = docx_on(inside),
                    "color" if in_rpr => {
                        run_fmt.text_rgb = attr_value(inside, "w:val")
                            .or_else(|| attr_value(inside, "val"))
                            .as_deref()
                            .and_then(docx_rgb);
                    }
                    "shd" if in_rpr => {
                        run_fmt.highlight_rgb = attr_value(inside, "w:fill")
                            .or_else(|| attr_value(inside, "fill"))
                            .as_deref()
                            .and_then(docx_rgb);
                    }
                    "sz" if in_rpr => {
                        run_fmt.font_size_pt = attr_value(inside, "w:val")
                            .or_else(|| attr_value(inside, "val"))
                            .and_then(|v| v.parse::<f32>().ok())
                            .map(|half_points| half_points / 2.0)
                            .filter(|size| *size > 0.0);
                    }
                    "rFonts" if in_rpr => {
                        let fonts = [
                            attr_value(inside, "w:ascii"),
                            attr_value(inside, "w:hAnsi"),
                            attr_value(inside, "ascii"),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>();
                        // A mono font makes this *run* inline code only. The old code also
                        // flagged the whole paragraph, so any paragraph containing an inline
                        // code span imported as a CodeBlock — including this app's own export.
                        if fonts.iter().any(|f| f.to_ascii_lowercase().contains("courier") || f.to_ascii_lowercase().contains("consolas") || f.to_ascii_lowercase().contains("mono")) {
                            run_fmt.inline_code = true;
                        } else if let Some(family) = fonts.first() {
                            run_fmt.font_family = Some(family.clone());
                        }
                    }
                    "br" | "tab" => {
                        if let Some(p) = &mut para {
                            if name == "br"
                                && attr_value(inside, "w:type").or_else(|| attr_value(inside, "type")).as_deref() == Some("page")
                            {
                                // The break follows this paragraph; the next one owes it.
                                break_before_next = true;
                            } else {
                                let text = if name == "br" { "\n" } else { "\t" };
                                push_run(p, text.to_string(), run_fmt.clone());
                            }
                        }
                    }
                    "blip" => {
                        if let (Some(p), Some(rid)) = (&mut para, attr_value(inside, "r:embed").or_else(|| attr_value(inside, "embed"))) {
                            p.embeds.push(rid);
                        }
                    }
                    "docPr" => {
                        if let Some(p) = &mut para
                            && let Some(descr) = attr_value(inside, "descr")
                        {
                            // attr_value already unescaped the value once.
                            p.alt = Some(descr);
                        }
                    }
                    "instrText" | "delText" => suppress += 1,
                    "hyperlink" => {
                        let target = attr_value(inside, "r:id")
                            .or_else(|| attr_value(inside, "id"))
                            .and_then(|rid| rels.get(&rid).cloned())
                            .or_else(|| attr_value(inside, "w:anchor").map(|anchor| format!("#{anchor}")));
                        link_stack.push(target);
                    }
                    "tblHeader" => {
                        // Marks the innermost table's first row as a repeating header.
                        if tables.last().is_some_and(|t| t.is_empty())
                            && rows.len() == tables.len()
                            && let Some(h) = header_rows.last_mut()
                        {
                            *h = true;
                        }
                    }
                    "tbl" => {
                        tables.push(Vec::new());
                        header_rows.push(false);
                    }
                    "tr" => rows.push(Vec::new()),
                    "tc" => {
                        cells.push(Vec::new());
                        cell_spans.push(1);
                    }
                    "gridSpan" => {
                        if let Some(span) = cell_spans.last_mut() {
                            // Capped: a hostile val must not pad a row to gigabytes.
                            *span = attr_value(inside, "w:val")
                                .or_else(|| attr_value(inside, "val"))
                                .and_then(|v| v.parse::<usize>().ok())
                                .unwrap_or(1)
                                .clamp(1, 128);
                        }
                    }
                    _ => {}
                }
            }
            Piece::Close(name) => {
                match name {
                    "p" => {
                        if let Some(p) = para.take() {
                            if let Some(c) = cells.last_mut() {
                                c.push(runs_text(&p.runs));
                            } else {
                                blocks.push(DocxBlock::Para(p));
                            }
                        }
                    }
                    "instrText" | "delText" => suppress = suppress.saturating_sub(1),
                    "hyperlink" => {
                        link_stack.pop();
                    }
                    "rPr" => in_rpr = false,
                    "tc" => {
                        let span = cell_spans.pop().unwrap_or(1);
                        if let (Some(r), Some(c)) = (rows.last_mut(), cells.pop()) {
                            r.push(c.join("\n"));
                            // Spanned holes import blank, keeping later cells aligned.
                            for _ in 1..span {
                                r.push(String::new());
                            }
                        }
                    }
                    "tr" => {
                        if let (Some(t), Some(r)) = (tables.last_mut(), rows.pop()) {
                            t.push(r);
                        }
                    }
                    "tbl" => {
                        if let Some(t) = tables.pop() {
                            let header = header_rows.pop().unwrap_or(false);
                            if tables.is_empty() {
                                blocks.push(DocxBlock::Table(t, header));
                            } else if let Some(c) = cells.last_mut() {
                                // Nested table: flatten into the enclosing cell's text.
                                let flat = t
                                    .iter()
                                    .map(|row| row.join("\t"))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                c.push(flat);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Piece::Text(text) => {
                if suppress == 0
                    && let Some(p) = &mut para
                {
                    let text = xml_unescape(text);
                    if !text.is_empty() {
                        let mut fmt = run_fmt.clone();
                        fmt.link = link_stack.last().cloned().flatten();
                        push_run(p, text, fmt);
                    }
                }
            }
        }
    }
    blocks
}

fn push_run(para: &mut DocxPara, text: String, format: TextFormat) {
    if let Some(last) = para.runs.last_mut()
        && last.format == format
    {
        last.text.push_str(&text);
    } else {
        para.runs.push(InlineRun { text, format });
    }
}

/// Word `.docx` import: paragraphs/styles/runs, tables, headers/footers (PAGE fields become
/// `{page}`/`{total}` again), checklists from `☐`/`☑` paragraphs, and embedded images.
pub fn import_docx(bytes: &[u8], id: impl Into<String>) -> InteropResult<Document> {
    let entries = zip_entries(bytes);
    let Some(document_xml) = zip_read(&entries, "word/document.xml") else {
        return Err(invalid("Not a Word document (no word/document.xml)"));
    };
    let document_xml = String::from_utf8_lossy(document_xml).into_owned();
    let rels: BTreeMap<String, String> = zip_read(&entries, "word/_rels/document.xml.rels")
        .map(|r| {
            let text = String::from_utf8_lossy(r);
            let mut map = BTreeMap::new();
            for piece in pieces(&text) {
                if let Piece::Open(inside, "Relationship") = piece
                    && let (Some(rid), Some(target)) = (attr_value(inside, "Id"), attr_value(inside, "Target"))
                {
                    map.insert(rid, target);
                }
            }
            map
        })
        .unwrap_or_default();
    let band = |part: &str| -> crate::document::ThreeColumnBand {
        let text = zip_read(&entries, part).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        let mut cells: Vec<String> = Vec::new();
        let mut current: Option<String> = None;
        // Which field the band is inside: a simple field's kind is known from its
        // instruction at open; a complex field's instruction text arrives as text.
        // `emitted` records that the token is already in the cell, so the field's cached
        // result runs are swallowed exactly until the field closes.
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum BandField {
            Instruction,
            Page,
            Total,
        }
        let mut field: Option<BandField> = None;
        let mut emitted = false;
        for piece in pieces(&text) {
            match piece {
                Piece::Open(inside, name) => {
                    if name == "tc" {
                        current = Some(String::new());
                        field = None;
                        emitted = false;
                    } else if name == "fldSimple" {
                        let instr = attr_value(inside, "w:instr").unwrap_or_default();
                        // NUMPAGES contains PAGE: test it first.
                        field = if instr.contains("NUMPAGES") {
                            Some(BandField::Total)
                        } else if instr.contains("PAGE") {
                            Some(BandField::Page)
                        } else {
                            None
                        };
                        emitted = false;
                    } else if name == "instrText" {
                        field = Some(BandField::Instruction);
                        emitted = false;
                    }
                }
                Piece::Close("tc") => {
                    field = None;
                    emitted = false;
                    if let Some(c) = current.take() {
                        cells.push(c);
                    }
                }
                Piece::Close("fldSimple") => {
                    // A field with no cached run still contributes its token.
                    if !emitted
                        && let Some(c) = &mut current
                    {
                        match field {
                            Some(BandField::Page) => c.push_str("{page}"),
                            Some(BandField::Total) => c.push_str("{total}"),
                            _ => {}
                        }
                    }
                    field = None;
                    emitted = false;
                }
                Piece::Close("instrText") => {
                    field = None;
                    emitted = false;
                }
                Piece::Text(t) => {
                    if let Some(c) = &mut current {
                        let t = xml_unescape(t);
                        match field {
                            Some(BandField::Page) if !emitted => {
                                c.push_str("{page}");
                                emitted = true;
                            }
                            Some(BandField::Total) if !emitted => {
                                c.push_str("{total}");
                                emitted = true;
                            }
                            Some(BandField::Instruction) if !emitted && t.contains("NUMPAGES") => {
                                c.push_str("{total}");
                                emitted = true;
                            }
                            Some(BandField::Instruction) if !emitted && t.contains("PAGE") => {
                                c.push_str("{page}");
                                emitted = true;
                            }
                            Some(_) => {} // cached result of an emitted field: swallow
                            None => c.push_str(&t),
                        }
                    }
                }
                _ => {}
            }
        }
        crate::document::ThreeColumnBand {
            left: cells.first().cloned().unwrap_or_default(),
            center: cells.get(1).cloned().unwrap_or_default(),
            right: cells.get(2).cloned().unwrap_or_default(),
        }
    };
    let header_footer = HeaderFooter { header: band("word/header1.xml"), footer: band("word/footer1.xml") };
    let lists = zip_read(&entries, "word/numbering.xml")
        .map(|bytes| docx_list_map(&String::from_utf8_lossy(bytes)))
        .unwrap_or_default();
    let parsed = docx_parse_blocks(&document_xml, &lists, &rels);
    let mut doc = Document::new(id.into(), "Imported Document".to_string(), StyleSet::default_presets());
    doc.header_footer = header_footer;
    // One pending buffer, flushed in encounter order: code and checklist paragraphs keep
    // their source order and never merge across each other.
    enum Pending {
        Code(Vec<String>),
        Checklist(Vec<ChecklistItem>),
    }
    let mut pending: Option<Pending> = None;
    let flush = |doc: &mut Document, pending: &mut Option<Pending>| {
        match pending.take() {
            Some(Pending::Code(lines)) => {
                let source = lines.join("\n");
                let at = doc.blocks.len().saturating_sub(1);
                doc.insert_block_after(at, StyleId::new("code"), BlockKind::Code(CodeBlock { language: "text".to_string(), source, show_line_numbers: false }));
            }
            Some(Pending::Checklist(items)) => {
                let at = doc.blocks.len().saturating_sub(1);
                doc.insert_checklist_after(at, items);
            }
            None => {}
        }
    };
    for block in parsed {
        match block {
            DocxBlock::Table(rows, header) => {
                flush(&mut doc, &mut pending);
                let row_count = rows.len().max(1);
                let col_count = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let at = doc.blocks.len().saturating_sub(1);
                let tid = doc.insert_table_after(at, row_count, col_count, header);
                // Write every cell, blanking the ones the source did not provide: the table
                // constructor's `Column N` placeholders must never leak into an import.
                for r in 0..row_count {
                    for c in 0..col_count {
                        let text = rows.get(r).and_then(|row| row.get(c)).map(String::as_str).unwrap_or("");
                        let _ = doc.replace_table_cell_range(tid, r * col_count + c, 0..usize::MAX, text);
                    }
                }
            }
            DocxBlock::Para(para) => {
                let text = runs_text(&para.runs);
                let style = para.style.as_deref().map(docx_style_map).unwrap_or("body");
                // Only a Code *paragraph style* makes a code block; a mono run inside a
                // paragraph stays an inline-code run.
                if style == "code" {
                    if matches!(pending, Some(Pending::Checklist(_))) {
                        flush(&mut doc, &mut pending);
                    }
                    match &mut pending {
                        Some(Pending::Code(lines)) => lines.push(text),
                        other => *other = Some(Pending::Code(vec![text])),
                    }
                    continue;
                }
                let checklist_item = text
                    .strip_prefix("☐ ")
                    .or_else(|| text.strip_prefix("[ ] "))
                    .map(|rest| ChecklistItem::new(rest.to_string(), false))
                    .or_else(|| {
                        text.strip_prefix("☑ ")
                            .or_else(|| text.strip_prefix("[x] "))
                            .or_else(|| text.strip_prefix("[X] "))
                            .map(|rest| ChecklistItem::new(rest.to_string(), true))
                    });
                if let Some(item) = checklist_item {
                    if matches!(pending, Some(Pending::Code(_))) {
                        flush(&mut doc, &mut pending);
                    }
                    match &mut pending {
                        Some(Pending::Checklist(items)) => items.push(item),
                        other => *other = Some(Pending::Checklist(vec![item])),
                    }
                    continue;
                }
                flush(&mut doc, &mut pending);
                let list = para.list;
                let indent = para.indent;
                // A paragraph holding only a drawing is the figure itself, not an empty
                // paragraph plus a figure.
                let image_only = !para.embeds.is_empty() && text.trim().is_empty();
                if !image_only {
                    let _ = doc.push_paragraph(style, "");
                    if let Some(last) = doc.blocks.last_mut()
                        && let BlockKind::Paragraph {
                            runs,
                            page_break_before,
                            list_override,
                            indent_level,
                            ..
                        } = &mut last.kind
                    {
                        *runs = if para.runs.is_empty() { vec![InlineRun::plain("")] } else { para.runs.clone() };
                        *page_break_before = para.page_break_before;
                        *list_override = list;
                        *indent_level = indent;
                    }
                }
                for rid in &para.embeds {
                    if let Some(target) = rels.get(rid) {
                        let part = format!("word/{target}");
                        if let Some(data) = zip_read(&entries, &part) {
                            let (intrinsic, format) = sniff_image(data)
                                .unwrap_or((ImageDimensions { width_px: 400, height_px: 300 }, "png"));
                            // Never import a figure larger than the page it must live on: fit it
                            // into the column and leave the caption room, without upscaling a
                            // small logo to the full page.
                            let (width, height) = intrinsic.scaled_to_fit(
                                doc.page_setup.content_width_pt(),
                                (doc.page_setup.content_height_pt() - 24.0).max(120.0),
                            );
                            let at = doc.blocks.len().saturating_sub(1);
                            doc.insert_image_after(
                                at,
                                ImageBlock {
                                    asset_id: target.clone(),
                                    alt_text: para
                                        .alt
                                        .clone()
                                        .filter(|a| !a.is_empty())
                                        .unwrap_or_else(|| text.clone()),
                                    intrinsic,
                                    display_width_pt: width.max(1.0),
                                    display_height_pt: height.max(1.0),
                                    visual: ImageVisualKind::External,
                                    align: TextAlign::Left,
                                    crop: Default::default(),
                                    page_break_before: para.page_break_before,
                                    asset_bytes: data.to_vec(),
                                    asset_format: format.to_string(),
                                },
                            );
                        }
                    }
                }
            }
        }
    }
    flush(&mut doc, &mut pending);
    if doc.blocks.is_empty() {
        let _ = doc.push_paragraph("body", "");
    }
    if doc.title == "Imported Document"
        && let Some(block) = doc.blocks.iter().find(|b| b.style.as_str() == "title" || b.style.as_str() == "heading-1")
    {
        let t = block.plain_text();
        if !t.trim().is_empty() {
            doc.title = t.chars().take(120).collect();
        }
    }
    doc.normalize_styles();
    Ok(doc)
}

// ── HTML import (Google Docs / web page route) ───────────────────────────────

/// Imports the HTML a browser export (including Google Docs' "web page" download) produces:
/// headings, paragraphs, quotes, code, lists, tables, and inline formats become typed blocks.
/// Named HTML entities beyond the five XML ones, as one declarative table read by
/// `html_unescape`: Latin-1 names in codepoint order (U+00A0..=U+00FF), then symbols/Greek.
const HTML_LATIN1_NAMES: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
    "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro",
    "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute",
    "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute",
    "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute",
    "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
    "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde",
    "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute",
    "ucirc", "uuml", "yacute", "thorn", "yuml",
];
const HTML_SYMBOL_ENTITIES: &[(&str, &str)] = &[
    ("ndash", "–"), ("mdash", "—"), ("lsquo", "‘"), ("rsquo", "’"), ("ldquo", "“"),
    ("rdquo", "”"), ("sbquo", "‚"), ("bdquo", "„"), ("dagger", "†"), ("Dagger", "‡"),
    ("bull", "•"), ("hellip", "…"), ("prime", "′"), ("Prime", "″"), ("lsaquo", "‹"),
    ("rsaquo", "›"), ("oline", "‾"), ("frasl", "⁄"), ("euro", "€"), ("trade", "™"),
    ("larr", "←"), ("uarr", "↑"), ("rarr", "→"), ("darr", "↓"), ("harr", "↔"),
    ("minus", "−"), ("lowast", "∗"), ("radic", "√"), ("infin", "∞"), ("cap", "∩"),
    ("cup", "∪"), ("ne", "≠"), ("equiv", "≡"), ("le", "≤"), ("ge", "≥"),
    ("Alpha", "Α"), ("Beta", "Β"), ("Gamma", "Γ"), ("Delta", "Δ"), ("Epsilon", "Ε"),
    ("Zeta", "Ζ"), ("Eta", "Η"), ("Theta", "Θ"), ("Iota", "Ι"), ("Kappa", "Κ"),
    ("Lambda", "Λ"), ("Mu", "Μ"), ("Nu", "Ν"), ("Xi", "Ξ"), ("Omicron", "Ο"), ("Pi", "Π"),
    ("Rho", "Ρ"), ("Sigma", "Σ"), ("Tau", "Τ"), ("Upsilon", "Υ"), ("Phi", "Φ"),
    ("Chi", "Χ"), ("Psi", "Ψ"), ("Omega", "Ω"), ("alpha", "α"), ("beta", "β"), ("gamma", "γ"),
    ("delta", "δ"), ("epsilon", "ε"), ("zeta", "ζ"), ("eta", "η"), ("theta", "θ"),
    ("iota", "ι"), ("kappa", "κ"), ("lambda", "λ"), ("mu", "μ"), ("nu", "ν"), ("xi", "ξ"),
    ("omicron", "ο"), ("pi", "π"), ("rho", "ρ"), ("sigmaf", "ς"), ("sigma", "σ"), ("tau", "τ"),
    ("upsilon", "υ"), ("phi", "φ"), ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"),
    ("thetasym", "ϑ"), ("upsih", "ϒ"), ("piv", "ϖ"),
];

fn html_entity(name: &str) -> Option<String> {
    if let Some(i) = HTML_LATIN1_NAMES.iter().position(|&n| n == name) {
        return char::from_u32(0xA0 + i as u32).map(|c| c.to_string());
    }
    HTML_SYMBOL_ENTITIES
        .iter()
        .find(|&&(n, _)| n == name)
        .map(|&(_, v)| v.to_string())
}

/// HTML unescaping: the XML entities plus the named HTML table above (single pass, so an
/// escaped `&amp;nbsp;` stays the literal text `&nbsp;`).
fn html_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let Some(end) = tail.find(';') else {
            out.push('&');
            break;
        };
        let entity = &tail[..end];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                let code = entity.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()));
                match code.and_then(char::from_u32) {
                    Some(c) if xml_char_ok(c) => out.push(c),
                    Some(_) => {}
                    None => match html_entity(entity) {
                        Some(s) => out.push_str(&s),
                        None => {
                            out.push('&');
                            out.push_str(entity);
                            out.push(';');
                        }
                    },
                }
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Minimal standard-base64 decoder for `data:` image URLs (padding optional).
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut vals = [0u8; 4];
        let mut n = 0usize;
        for &c in chunk {
            if c == b'=' {
                break;
            }
            vals[n] = val(c)?;
            n += 1;
        }
        if n < 2 {
            return None;
        }
        out.push((vals[0] << 2) | (vals[1] >> 4));
        if n > 2 {
            out.push(((vals[1] & 0xF) << 4) | (vals[2] >> 2));
        }
        if n > 3 {
            out.push(((vals[2] & 0x3) << 6) | vals[3]);
        }
    }
    Some(out)
}

fn css_rgb(value: &str) -> Option<u32> {
    let v = value.trim();
    if let Some(hex) = v.strip_prefix('#') {
        if hex.len() == 6 {
            return u32::from_str_radix(hex, 16).ok();
        }
        if hex.len() == 3 {
            let mut rgb = 0u32;
            for c in hex.chars() {
                let d = c.to_digit(16)?;
                rgb = (rgb << 8) | (d * 17);
            }
            return Some(rgb);
        }
        return None;
    }
    let inner = v.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')'))?;
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut rgb = 0u32;
    for part in parts {
        rgb = (rgb << 8) | u32::from(part.trim().parse::<u8>().ok()?);
    }
    Some(rgb)
}

/// One `<span style="…">` as a format delta: only the properties present override.
fn span_delta(inside: &str) -> TextFormat {
    let mut delta = TextFormat::default();
    let Some(style) = attr_value_decoded(inside, "style", html_unescape) else {
        return delta;
    };
    for declaration in style.split(';') {
        let Some((key, value)) = declaration.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        match key.as_str() {
            "color" => delta.text_rgb = css_rgb(value),
            "background" | "background-color" => delta.highlight_rgb = css_rgb(value),
            "font-family" => {
                let family = value.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
                if !family.is_empty() {
                    delta.font_family = Some(family.to_string());
                }
            }
            "font-weight" => {
                let w = value.to_ascii_lowercase();
                if w == "bold" || w == "bolder" || w.parse::<u32>().is_ok_and(|n| n >= 600) {
                    delta.bold = true;
                }
            }
            "font-style" if value.eq_ignore_ascii_case("italic") => delta.italic = true,
            "text-decoration" if value.to_ascii_lowercase().contains("underline") => delta.underline = true,
            _ => {}
        }
    }
    delta
}

/// Layers one span delta over the accumulated format (present properties win).
fn apply_delta(format: &mut TextFormat, delta: &TextFormat) {
    if delta.bold {
        format.bold = true;
    }
    if delta.italic {
        format.italic = true;
    }
    if delta.underline {
        format.underline = true;
    }
    if delta.strikethrough {
        format.strikethrough = true;
    }
    if delta.inline_code {
        format.inline_code = true;
    }
    if delta.font_family.is_some() {
        format.font_family.clone_from(&delta.font_family);
    }
    if delta.font_size_pt.is_some() {
        format.font_size_pt = delta.font_size_pt;
    }
    if delta.text_rgb.is_some() {
        format.text_rgb = delta.text_rgb;
    }
    if delta.highlight_rgb.is_some() {
        format.highlight_rgb = delta.highlight_rgb;
    }
}

enum HtmlPiece {
    Para(String, Vec<InlineRun>),
    /// Cell texts row by row, plus whether a `<th>` marked the first row as header.
    Table(Vec<Vec<String>>, bool),
    Image { bytes: Vec<u8>, format: String, alt: String, intrinsic: ImageDimensions },
    Divider,
}

/// Google Docs / web-page HTML import: headings, paragraphs, lists, quotes, code, tables
/// (structured cells, `<th>` headers), images (data URLs decoded, remote sources kept as
/// figure placeholders), dividers, named entities, and span styling.
pub fn import_html(text: &str, id: impl Into<String>) -> InteropResult<Document> {
    let mut blocks: Vec<HtmlPiece> = Vec::new();
    let mut current: Option<(String, Vec<InlineRun>)> = None;
    let mut fmt_stack: Vec<FormatFlag> = Vec::new();
    let mut span_stack: Vec<TextFormat> = Vec::new();
    let mut link_stack: Vec<Option<String>> = Vec::new();
    let mut table: Option<Vec<Vec<String>>> = None;
    let mut table_header = false;
    let mut row: Option<Vec<String>> = None;
    let mut cell_text = String::new();
    // Grid columns the open cell spans (colspan); rowspan occupancy is not modelled.
    let mut cell_span = 1usize;
    let mut lists: Vec<ListKind> = Vec::new();
    let mut quote_depth = 0usize;
    let heading_style = |name: &str| match name {
        "h1" => Some("title"),
        "h2" => Some("heading-1"),
        "h3" => Some("heading-2"),
        "h4" | "h5" | "h6" => Some("heading-3"),
        "blockquote" => Some("quote"),
        "pre" => Some("code"),
        _ => None,
    };
    /// Line break inside a table cell: once, between content (Google Docs wraps cell
    /// paragraphs in <p> and breaks lines with <br>; both are newlines, not glue).
    fn cell_break(cell: &mut String) {
        if !cell.is_empty() && !cell.ends_with('\n') {
            cell.push('\n');
        }
    }
    fn flush_current(current: &mut Option<(String, Vec<InlineRun>)>, blocks: &mut Vec<HtmlPiece>) {
        if let Some((style, runs)) = current.take()
            && (!runs_text(&runs).trim().is_empty() || style == "body")
        {
            blocks.push(HtmlPiece::Para(style, runs));
        }
    }
    let current_format = |fmt_stack: &[FormatFlag], span_stack: &[TextFormat], link_stack: &[Option<String>]| {
        let mut format = TextFormat::default();
        for flag in fmt_stack {
            format.set(*flag, true);
        }
        for delta in span_stack {
            apply_delta(&mut format, delta);
        }
        format.link = link_stack.last().cloned().flatten();
        format
    };
    for piece in pieces(text) {
        match piece {
            Piece::Open(inside, name) => {
                match name {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" => {
                        if name == "blockquote" {
                            quote_depth += 1;
                        }
                        if row.is_none() {
                            flush_current(&mut current, &mut blocks);
                            current = Some((heading_style(name).unwrap_or("body").to_string(), Vec::new()));
                        }
                    }
                    "p" | "div" | "figcaption" => {
                        if row.is_some() {
                            cell_break(&mut cell_text);
                        } else if row.is_none() {
                            if quote_depth > 0
                                && current.as_ref().is_some_and(|(style, _)| style == "quote")
                            {
                                // A paragraph inside a blockquote continues the quote block
                                // instead of resetting it to body text.
                            } else {
                                flush_current(&mut current, &mut blocks);
                                let style = if quote_depth > 0 { "quote" } else { "body" };
                                current = Some((style.to_string(), Vec::new()));
                            }
                        }
                    }
                    "ul" => lists.push(ListKind::Bullet),
                    "ol" => lists.push(ListKind::Decimal),
                    "li" => {
                        flush_current(&mut current, &mut blocks);
                        // A list item's marker survives as a sentinel style until the rebuild.
                        let style = match lists.last() {
                            Some(ListKind::Decimal) => "ew-numbered",
                            _ => "ew-bullet",
                        };
                        current = Some((style.to_string(), Vec::new()));
                    }
                    "b" | "strong" => fmt_stack.push(FormatFlag::Bold),
                    "i" | "em" => fmt_stack.push(FormatFlag::Italic),
                    "u" => fmt_stack.push(FormatFlag::Underline),
                    "s" | "strike" => fmt_stack.push(FormatFlag::Strikethrough),
                    "code" => fmt_stack.push(FormatFlag::InlineCode),
                    "span" => span_stack.push(span_delta(inside)),
                    "a" => link_stack.push(attr_value_decoded(inside, "href", html_unescape).filter(|h| !h.is_empty())),
                    "br" => {
                        if row.is_some() {
                            cell_break(&mut cell_text);
                        } else if let Some((_, runs)) = &mut current {
                            let format = current_format(&fmt_stack, &span_stack, &link_stack);
                            runs.push(InlineRun { text: "\n".to_string(), format });
                        }
                    }
                    "hr" => {
                        flush_current(&mut current, &mut blocks);
                        blocks.push(HtmlPiece::Divider);
                    }
                    "img" => {
                        // Drop a still-empty wrapper paragraph (a figure's <div>) entirely.
                        match current.take() {
                            Some((style, runs)) if !runs_text(&runs).trim().is_empty() => {
                                blocks.push(HtmlPiece::Para(style, runs));
                            }
                            _ => {}
                        }
                        // Images are never silently dropped: a data URL decodes to real bytes,
                        // any other source keeps its place and alt text as a figure well.
                        let alt = attr_value_decoded(inside, "alt", html_unescape).unwrap_or_default();
                        match attr_value_decoded(inside, "src", html_unescape).unwrap_or_default().strip_prefix("data:") {
                            Some(rest) => {
                                let (meta, data) = rest.split_once(',').unwrap_or(("", ""));
                                let bytes = if meta.contains("base64") {
                                    base64_decode(data).unwrap_or_default()
                                } else {
                                    data.as_bytes().to_vec()
                                };
                                let (intrinsic, format) = sniff_image(&bytes)
                                    .unwrap_or((ImageDimensions { width_px: 400, height_px: 300 }, "png"));
                                blocks.push(HtmlPiece::Image {
                                    bytes,
                                    format: format.to_string(),
                                    alt,
                                    intrinsic,
                                });
                            }
                            None => blocks.push(HtmlPiece::Image {
                                bytes: Vec::new(),
                                format: String::new(),
                                alt,
                                intrinsic: ImageDimensions { width_px: 400, height_px: 300 },
                            }),
                        }
                    }
                    "figure" => {
                        flush_current(&mut current, &mut blocks);
                    }
                    "table" => {
                        table = Some(Vec::new());
                        table_header = false;
                    }
                    "tr" => row = Some(Vec::new()),
                    "td" => {
                        cell_text = String::new();
                        cell_span = attr_value_decoded(inside, "colspan", html_unescape)
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 128);
                    }
                    "th" => {
                        cell_text = String::new();
                        cell_span = attr_value_decoded(inside, "colspan", html_unescape)
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 128);
                        if table.as_ref().is_some_and(|t| t.is_empty()) {
                            table_header = true;
                        }
                    }
                    _ => {}
                }
            }
            Piece::Close(name) => {
                match name {
                    "blockquote" => {
                        quote_depth = quote_depth.saturating_sub(1);
                        if row.is_none() {
                            flush_current(&mut current, &mut blocks);
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "p" | "li" | "div" | "figcaption" => {
                        if row.is_none() {
                            flush_current(&mut current, &mut blocks);
                        } else if matches!(name, "p" | "div") {
                            cell_break(&mut cell_text);
                        }
                    }
                    "ul" | "ol" => {
                        lists.pop();
                        flush_current(&mut current, &mut blocks);
                    }
                    // Closing a nested identical tag ends only the innermost instance.
                    "b" | "strong" => pop_flag(&mut fmt_stack, FormatFlag::Bold),
                    "i" | "em" => pop_flag(&mut fmt_stack, FormatFlag::Italic),
                    "u" => pop_flag(&mut fmt_stack, FormatFlag::Underline),
                    "s" | "strike" => pop_flag(&mut fmt_stack, FormatFlag::Strikethrough),
                    "code" => pop_flag(&mut fmt_stack, FormatFlag::InlineCode),
                    "span" => {
                        span_stack.pop();
                    }
                    "a" => {
                        link_stack.pop();
                    }
                    "td" | "th" => {
                        if let Some(r) = &mut row {
                            // Drop the trailing break a closing </p> added; cell text
                            // itself never ends on a separator.
                            let cell = std::mem::take(&mut cell_text);
                            r.push(cell.trim_end_matches('\n').to_string());
                            // Spanned holes import blank, keeping later cells aligned.
                            for _ in 1..cell_span {
                                r.push(String::new());
                            }
                            cell_span = 1;
                        }
                    }
                    "tr" => {
                        if let (Some(t), Some(r)) = (&mut table, row.take()) {
                            t.push(r);
                        }
                    }
                    "table" => {
                        if let Some(t) = table.take() {
                            let header = table_header;
                            table_header = false;
                            flush_current(&mut current, &mut blocks);
                            blocks.push(HtmlPiece::Table(t, header));
                        }
                    }
                    _ => {}
                }
            }
            Piece::Text(raw) => {
                let text = html_unescape(raw);
                if row.is_some() {
                    cell_text.push_str(&text);
                } else if let Some((style, runs)) = &mut current {
                    let mut format = current_format(&fmt_stack, &span_stack, &link_stack);
                    if style == "code" {
                        format.inline_code = false;
                    }
                    if let Some(last) = runs.last_mut()
                        && last.format == format
                    {
                        last.text.push_str(&text);
                    } else {
                        runs.push(InlineRun { text, format });
                    }
                }
            }
        }
    }
    flush_current(&mut current, &mut blocks);
    // Rebuild in order: <pre> code, HTML tables and images become their typed block kinds
    // here, since finish_document builds paragraphs only.
    let title: String = blocks
        .iter()
        .find_map(|piece| match piece {
            HtmlPiece::Para(style, runs) if style == "title" || style == "heading-1" => {
                let t = runs_text(runs);
                (!t.trim().is_empty()).then_some(t)
            }
            _ => None,
        })
        .unwrap_or_else(|| "Imported Document".to_string());
    let mut ordered = Document::new(id.into(), title, StyleSet::default_presets());
    for piece in &blocks {
        match piece {
            HtmlPiece::Table(rows, header) => {
                let row_count = rows.len().max(1);
                let col_count = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let at = ordered.blocks.len();
                let tid = ordered.insert_table_after(at.saturating_sub(1), row_count, col_count, *header);
                // Every cell is written (missing ones blank), so constructor placeholders
                // and flattened \n/\t sentinels can never corrupt the shape.
                for r in 0..row_count {
                    for c in 0..col_count {
                        let text = rows.get(r).and_then(|row| row.get(c)).map(String::as_str).unwrap_or("");
                        let _ = ordered.replace_table_cell_range(tid, r * col_count + c, 0..usize::MAX, text);
                    }
                }
            }
            HtmlPiece::Image { bytes, format, alt, intrinsic } => {
                let (width, height) = intrinsic.scaled_to_fit(
                    ordered.page_setup.content_width_pt(),
                    (ordered.page_setup.content_height_pt() - 24.0).max(120.0),
                );
                let at = ordered.blocks.len();
                ordered.insert_image_after(
                    at.saturating_sub(1),
                    ImageBlock {
                        asset_id: if bytes.is_empty() { alt.clone() } else { format!("image.{format}") },
                        alt_text: alt.clone(),
                        intrinsic: *intrinsic,
                        display_width_pt: width.max(1.0),
                        display_height_pt: height.max(1.0),
                        visual: ImageVisualKind::External,
                        align: TextAlign::Left,
                        crop: Default::default(),
                        page_break_before: false,
                        asset_bytes: bytes.clone(),
                        asset_format: format.clone(),
                    },
                );
            }
            HtmlPiece::Divider => {
                ordered.insert_divider_after(ordered.blocks.len().saturating_sub(1));
            }
            HtmlPiece::Para(style, runs) => {
                if style == "code" {
                    let at = ordered.blocks.len();
                    ordered.insert_block_after(
                        at.saturating_sub(1),
                        StyleId::new("code"),
                        BlockKind::Code(CodeBlock { language: "text".to_string(), source: runs_text(runs), show_line_numbers: false }),
                    );
                } else {
                    let list = match style.as_str() {
                        "ew-bullet" => Some(ListKind::Bullet),
                        "ew-numbered" => Some(ListKind::Decimal),
                        _ => None,
                    };
                    let para_style = if list.is_some() { "body" } else { style.as_str() };
                    let _ = ordered.push_paragraph(para_style, "");
                    if let Some(last) = ordered.blocks.last_mut()
                        && let BlockKind::Paragraph { runs: slot, list_override, .. } = &mut last.kind
                    {
                        *slot = if runs.is_empty() { vec![InlineRun::plain("")] } else { runs.clone() };
                        if let Some(kind) = list {
                            *list_override = Some(kind);
                        }
                    }
                }
            }
        }
    }
    if ordered.blocks.is_empty() {
        let _ = ordered.push_paragraph("body", "");
    }
    ordered.normalize_styles();
    Ok(ordered)
}

fn pop_flag(stack: &mut Vec<FormatFlag>, flag: FormatFlag) {
    if let Some(pos) = stack.iter().rposition(|&f| f == flag) {
        stack.remove(pos);
    }
}

// ── Apple Pages (.pages) best-effort text extraction ─────────────────────────

/// Decodes one Snappy block (the compression inside Pages' IWA chunks).
fn snappy_decode(block: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut i = 0usize;
    let mut len = 0usize;
    let mut shift = 0u32;
    loop {
        let byte = *block.get(i)?;
        i += 1;
        len |= usize::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return None;
        }
    }
    if len != expected && expected != 0 {
        // expected is a hint from the frame; trust the block's own length.
    }
    // The length preamble is attacker-controlled: never allocate it unchecked (the claim can
    // be 2^35 from a 6-byte input). Reject past the cap, and reserve fallibly.
    if len as u64 > MAX_DECODED_BYTES {
        return None;
    }
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve(len).ok()?;
    while i < block.len() {
        // Copies can expand past the claimed length; stop before the buffer grows unbounded.
        if out.len() > len {
            return None;
        }
        let tag = block[i];
        i += 1;
        match tag & 0x03 {
            0 => {
                let mut lit_len = usize::from(tag >> 2) + 1;
                if lit_len > 60 {
                    let extra = lit_len - 61;
                    let mut v = 0usize;
                    for k in 0..=extra {
                        v |= usize::from(*block.get(i + k)?) << (8 * k);
                    }
                    i += extra + 1;
                    lit_len = v + 1;
                }
                let lit = block.get(i..i + lit_len)?;
                out.extend_from_slice(lit);
                i += lit_len;
            }
            1 => {
                let copy_len = usize::from((tag >> 2) & 0x7) + 4;
                let offset = (usize::from(tag & 0xE0) << 3) | usize::from(*block.get(i)?);
                i += 1;
                snappy_copy(&mut out, offset, copy_len)?;
            }
            2 => {
                let copy_len = usize::from(tag >> 2) + 1;
                let offset = usize::from(u16::from_le_bytes([*block.get(i)?, *block.get(i + 1)?]));
                i += 2;
                snappy_copy(&mut out, offset, copy_len)?;
            }
            _ => {
                let copy_len = usize::from(tag >> 2) + 1;
                let offset = u32::from_le_bytes([*block.get(i)?, *block.get(i + 1)?, *block.get(i + 2)?, *block.get(i + 3)?]) as usize;
                i += 4;
                snappy_copy(&mut out, offset, copy_len)?;
            }
        }
    }
    (out.len() == len).then_some(out)
}

fn snappy_copy(out: &mut Vec<u8>, offset: usize, len: usize) -> Option<()> {
    if offset == 0 || offset > out.len() {
        return None;
    }
    let start = out.len() - offset;
    for k in 0..len {
        let b = out[start + k];
        out.push(b);
    }
    Some(())
}

/// Decodes an IWA stream: Snappy-framed chunks when framed, else one raw Snappy block.
fn iwa_decompress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut framed = false;
    while i + 4 <= data.len() {
        let chunk_type = data[i];
        let chunk_len = u32::from_le_bytes([data[i + 1], data[i + 2], data[i + 3], 0]) as usize;
        let body_at = i + 4;
        let Some(body_end) = body_at.checked_add(chunk_len) else { break };
        let Some(body) = data.get(body_at..body_end) else { break };
        match chunk_type {
            0x00 => {
                framed = true;
                if let Some(decoded) = snappy_decode(body.get(4..).unwrap_or(body), 0) {
                    out.extend_from_slice(&decoded);
                } else if let Some(decoded) = snappy_decode(body, 0) {
                    out.extend_from_slice(&decoded);
                }
            }
            0x01 => {
                framed = true;
                out.extend_from_slice(body.get(4..).unwrap_or(body));
            }
            0xFF => {
                framed = true;
            }
            _ => break,
        }
        i = body_at + chunk_len;
    }
    if framed && !out.is_empty() {
        out
    } else {
        snappy_decode(data, 0).unwrap_or_else(|| data.to_vec())
    }
}

fn protobuf_strings(data: &[u8], depth: usize, out: &mut Vec<String>) {
    if depth > 8 || data.len() < 2 {
        return;
    }
    let mut i = 0usize;
    let mut ok = true;
    while i < data.len() {
        // field key varint
        let mut key = 0u64;
        let mut shift = 0u32;
        loop {
            let Some(&b) = data.get(i) else { ok = false; break };
            i += 1;
            key |= u64::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 63 { ok = false; break; }
        }
        if !ok || key == 0 {
            break;
        }
        match key & 0x7 {
            0 => {
                // varint value
                loop {
                    let Some(&b) = data.get(i) else { ok = false; break };
                    i += 1;
                    if b & 0x80 == 0 {
                        break;
                    }
                }
                if !ok { break; }
            }
            2 => {
                let mut len = 0u64;
                let mut shift = 0u32;
                loop {
                    let Some(&b) = data.get(i) else { ok = false; break };
                    i += 1;
                    len |= u64::from(b & 0x7F) << shift;
                    if b & 0x80 == 0 {
                        break;
                    }
                    shift += 7;
                    if shift > 63 { ok = false; break; }
                }
                if !ok {
                    break;
                }
                let len = len as usize;
                let Some(payload_end) = i.checked_add(len) else { break };
                let Some(payload) = data.get(i..payload_end) else { break };
                if let Ok(text) = std::str::from_utf8(payload)
                    && text.chars().count() >= 2
                    && text.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).count() * 10
                        >= text.chars().count() * 8
                    && text.chars().any(|c| c.is_alphabetic())
                {
                    out.push(text.to_string());
                }
                protobuf_strings(payload, depth + 1, out);
                i += len;
            }
            1 => {
                if data.get(i..i + 8).is_none() { break; }
                i += 8;
            }
            5 => {
                if data.get(i..i + 4).is_none() { break; }
                i += 4;
            }
            _ => break,
        }
    }
}

/// Best-effort text extraction from an Apple Pages `.pages` bundle (a ZIP of IWA/protobuf
/// streams): returns the readable strings in document order. Styles are not recovered.
pub fn extract_pages_text(bytes: &[u8]) -> InteropResult<Vec<String>> {
    let entries = zip_entries(bytes);
    if entries.is_empty() {
        return Err(invalid("Not a Pages bundle (no readable ZIP entries)"));
    }
    let mut iwa_blobs: Vec<Vec<u8>> = Vec::new();
    for (name, data) in &entries {
        if name.ends_with(".iwa") {
            iwa_blobs.push(data.clone());
        } else if name.ends_with(".zip") {
            for (inner_name, inner) in zip_entries(data) {
                if inner_name.ends_with(".iwa") {
                    iwa_blobs.push(inner);
                }
            }
        }
    }
    if iwa_blobs.is_empty() {
        return Err(invalid("No document streams found in this Pages bundle"));
    }
    let mut lines: Vec<String> = Vec::new();
    for blob in &iwa_blobs {
        let decompressed = iwa_decompress(blob);
        let mut found = Vec::new();
        protobuf_strings(&decompressed, 0, &mut found);
        for text in found {
            let cleaned = text.trim();
            if cleaned.len() >= 2 && !lines.iter().any(|l| l == cleaned) {
                lines.push(cleaned.to_string());
            }
        }
    }
    if lines.is_empty() {
        return Err(invalid("No readable text found in this Pages document (best-effort extraction)"));
    }
    Ok(lines)
}

/// Imports a `.pages` bundle as structured blocks from its extracted text: short fragments
/// become headings only when they lead the first lines, the rest is Body text.
pub fn import_pages(bytes: &[u8], id: impl Into<String>) -> InteropResult<Document> {
    let lines = extract_pages_text(bytes)?;
    let mut blocks: Vec<(String, Vec<InlineRun>)> = Vec::new();
    for line in lines {
        blocks.push(("body".to_string(), plain_runs(line.trim())));
    }
    Ok(finish_document(id.into(), blocks, HeaderFooter::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FormatFlag, StyleSet};

    fn rich_doc() -> Result<Document, crate::CoreError> {
        let mut d = Document::new("x", "Spec Report", StyleSet::assignment_qa_preset());
        d.header_footer.header.center = "{title}".to_string();
        d.header_footer.footer.right = "Page {page} of {total}".to_string();
        d.push_paragraph("title", "Spec Report")?;
        d.push_paragraph("heading-1", "Overview")?;
        let p = d.push_paragraph("body", "plain bold text")?;
        d.toggle_inline_format(p, 6..10, FormatFlag::Bold)?;
        d.mutate_format_doc_range(crate::DocPos::at(2, 0), crate::DocPos::at(2, 5), |f| {
            f.text_rgb = Some(0x7c3aed);
            f.font_size_pt = Some(12.5);
        });
        if let BlockKind::Paragraph { page_break_before, .. } = &mut d.blocks[1].kind {
            *page_break_before = true;
        }
        d.push_code_block("rust", "fn a() {}", true)?;
        let t = d.insert_table_after(3, 2, 2, true);
        let _ = d.replace_table_cell_range(t, 2, 0..0, "cell");
        d.insert_checklist_after(4, vec![ChecklistItem::new("ship it", true), ChecklistItem::new("test it", false)]);
        d.insert_math_after(5, "e = mc^2", true);
        d.push_paragraph("question", "Why?")?;
        Ok(d)
    }

    #[test]
    fn pdf_td_moves_only_break_lines_on_vertical_movement() {
        // (name, content stream, expected lines): a Td with ty=0 keeps the line (columns
        // on one baseline), a zero Td is a no-op, ty!=0 breaks — the operands decide.
        let cases: Vec<(&str, &[u8], Vec<&str>)> = vec![
            ("horizontal column move keeps the line", b"BT (Left) Tj 100 0 Td (Center) Tj ET", vec!["Left Center"]),
            ("zero move is a no-op", b"BT (A) Tj 0 0 Td (B) Tj ET", vec!["AB"]),
            ("vertical move breaks", b"BT (A) Tj 0 -12 Td (B) Tj ET", vec!["A", "B"]),
            ("diagonal move breaks", b"BT (A) Tj 5 -3 TD (B) Tj ET", vec!["A", "B"]),
            ("decimal operands", b"BT (A) Tj 12.5 -0.5 Td (B) Tj ET", vec!["A", "B"]),
        ];
        for (name, content, expected) in cases {
            assert_eq!(pdf_stream_lines(content), expected, "case: {name}");
        }
    }

    #[test]
    fn pdf_export_import_round_trip() -> Result<(), crate::CoreError> {
        let doc = rich_doc()?;
        let pdf = export_pdf(&doc);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&pdf).contains("(Page 1 of"));
        let back = import_pdf(&pdf, "imp")?;
        let text = back.blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>().join("\n");
        for needle in ["Spec Report", "plain bold text", "fn a() {}"] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
        Ok(())
    }

    #[test]
    fn pdf_winansi_punctuation_survives_both_directions() -> Result<(), crate::CoreError> {
        // WinAnsi-only punctuation (€, curly quotes, dashes…) must round-trip, and raw
        // 0x80..=0x9F bytes in a foreign PDF must decode to it, not to C1 controls.
        let mut doc = rich_doc()?;
        doc.push_paragraph("body", "“quoted” — it’s €5…")?;
        let back = import_pdf(&export_pdf(&doc), "imp")?;
        let text = back.blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("“quoted” — it’s €5…"), "missing WinAnsi text in:\n{text}");
        assert!(!text.chars().any(|c| ('\u{80}'..='\u{9f}').contains(&c)), "C1 control leaked into:\n{text:?}");
        Ok(())
    }

    #[test]
    fn docx_export_import_round_trip() -> Result<(), crate::CoreError> {
        let doc = rich_doc()?;
        let bytes = export_docx(&doc);
        assert!(bytes.starts_with(b"PK\x03\x04"));
        // Entries are stored (uncompressed), so the XML is readable in the archive bytes.
        let xml = String::from_utf8_lossy(&bytes);
        for needle in [
            "<w:pageBreakBefore/>",
            "<w:color w:val=\"7C3AED\"/>",
            "<w:sz w:val=\"25\"/>",
            "<w:trPr><w:tblHeader/></w:trPr>",
        ] {
            assert!(xml.contains(needle), "exported DOCX is missing {needle}");
        }
        let back = import_docx(&bytes, "imp")?;
        let kinds: Vec<&str> = back.blocks.iter().map(|b| match &b.kind {
            BlockKind::Code(_) => "code",
            BlockKind::Table(_) => "table",
            BlockKind::Checklist(_) => "checklist",
            BlockKind::Paragraph { .. } => "para",
            _ => "other",
        }).collect();
        assert!(kinds.contains(&"code"), "{kinds:?}");
        assert!(kinds.contains(&"table"), "{kinds:?}");
        assert!(kinds.contains(&"checklist"), "{kinds:?}");
        let text = back.blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>().join("\n");
        for needle in ["plain bold text", "fn a() {}", "cell", "ship it", "Q1. Why?"] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
        assert_eq!(back.header_footer.footer.right, "Page {page} of {total}");
        let bold_found = back.blocks.iter().any(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => runs.iter().any(|r| r.text.contains("bold") && r.format.bold),
            _ => false,
        });
        assert!(bold_found, "bold run lost");
        let styled = back.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => runs
                .iter()
                .find(|r| r.text.contains("plain"))
                .map(|r| (r.format.text_rgb, r.format.font_size_pt)),
            _ => None,
        });
        assert_eq!(styled, Some((Some(0x7c3aed), Some(12.5))), "run colour and size round-trip");
        let imported_page_break = back.blocks.iter().any(|b| {
            b.style.as_str() == "heading-1"
                && matches!(b.kind, BlockKind::Paragraph { page_break_before: true, .. })
        });
        assert!(imported_page_break, "page break before a heading round-trips");
        Ok(())
    }

    #[test]
    fn docx_import_keeps_runs_order_and_real_text() -> Result<(), crate::CoreError> {
        // Crafted WordprocessingML covering the verified import corruptions: a mono run mid-
        // paragraph, code/checklist interleaving, field instructions, tracked deletions, a
        // ragged headerless table, and a nested table.
        let para = |inner: &str| format!("<w:p>{inner}</w:p>");
        let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
        let mono_run = |text: &str| {
            format!("<w:r><w:rPr><w:rFonts w:ascii=\"Courier New\"/></w:rPr><w:t>{text}</w:t></w:r>")
        };
        let body = format!(
            "{}{code}{check2}{field}{deleted}{table}{nested}",
            para(&format!("{}{}{}", run("run "), mono_run("code()"), run(" together"))),
            code = para(&format!(
                "<w:pPr><w:pStyle w:val=\"Code\"/></w:pPr>{}",
                run("let x = 1;")
            )),
            check2 = para(&run("☐ second task")),
            field = para(&format!(
                "{}{}{}",
                run("Page "),
                "<w:r><w:instrText> PAGE </w:instrText></w:r>",
                run(" end")
            )),
            deleted = para(&format!(
                "{}{}",
                run("kept "),
                "<w:r><w:delText>deleted words</w:delText></w:r>"
            )),
            table = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>only</w:t></w:r></w:p></w:tc></w:tr>\
                     <w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
            nested = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>outer</w:t></w:r></w:p>\
                      <w:tbl><w:tr><w:tc><w:p><w:r><w:t>inner</w:t></w:r></w:p></w:tc></w:tr></w:tbl>\
                      </w:tc></w:tr></w:tbl>",
        );
        // The first paragraph also precedes a checklist item in the source-order check below.
        let body = format!("{}{body}", para(&run("☐ first task")));
        let xml = format!("<w:document xmlns:w=\"x\"><w:body>{body}</w:body></w:document>");
        let bytes = zip_store(&[("word/document.xml", xml.as_bytes())]);
        let doc = import_docx(&bytes, "imp")?;
        let kinds: Vec<&str> = doc
            .blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Code(_) => "code",
                BlockKind::Table(_) => "table",
                BlockKind::Checklist(_) => "checklist",
                BlockKind::Paragraph { .. } => "para",
                _ => "other",
            })
            .collect();
        // Source order: checklist, (mono para is inside body after first task? see below)
        let texts: Vec<String> = doc.blocks.iter().map(|b| b.plain_text()).collect();
        // Interleaved code/checklist keep encounter order (checklist, code, checklist groupings
        // flushed as encountered): a checklist appears before the code block.
        let first_checklist = kinds.iter().position(|k| *k == "checklist");
        let code_at = kinds.iter().position(|k| *k == "code");
        assert!(first_checklist.is_some() && code_at.is_some(), "a checklist and a code block");
        let (first_checklist, code_at) = (first_checklist.unwrap_or(usize::MAX), code_at.unwrap_or(usize::MAX));
        assert!(first_checklist < code_at, "checklist before code, kinds={kinds:?}");
        // The mono paragraph stayed a paragraph with its runs intact.
        let mono_para = doc.blocks.iter().find(|b| b.plain_text().starts_with("run code()"));
        assert!(mono_para.is_some(), "mono para");
        if let Some(mono_para) = mono_para {
            assert!(matches!(mono_para.kind, BlockKind::Paragraph { .. }), "mono run does not make a code block");
        }
        let all = texts.join("\n");
        assert!(all.contains("first task") && all.contains("second task"), "both tasks: {all}");
        assert!(all.contains("let x = 1;"), "code text: {all}");
        assert!(!all.contains("PAGE"), "field instruction is not text: {all}");
        assert!(all.contains("Page  end"), "field surroundings kept without the instruction: {all}");
        assert!(!all.contains("deleted words"), "tracked deletion dropped: {all}");
        // Ragged headerless table: no phantom header cells, missing cell blank.
        let ragged = doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::Table(_)) && b.plain_text().contains("only"));
        assert!(ragged.is_some(), "ragged table");
        let ragged = ragged.unwrap_or(&doc.blocks[0]);
        assert!(!all.contains("Column "), "no placeholder leaks: {all}");
        if let BlockKind::Table(t) = &ragged.kind {
            assert!(!t.header_row, "no tblHeader in source, none imported");
            assert_eq!(t.cell_text(1), "", "unprovided header cell is blank");
        }
        // Nested table: the outer cell kept its text.
        assert!(all.contains("outer"), "outer table survives nesting: {all}");
        Ok(())
    }

    #[test]
    fn hyperlinks_round_trip_through_every_format() -> Result<(), crate::CoreError> {
        let mut doc = rich_doc()?;
        let _ = doc.push_paragraph("body", "see the site and quote")?;
        let blk = doc.blocks.len() - 1;
        doc.mutate_format_doc_range(crate::DocPos::at(blk, 8), crate::DocPos::at(blk, 12), |f| {
            f.bold = true;
            f.link = Some("https://example.com/x".to_string());
        });
        doc.mutate_format_doc_range(crate::DocPos::at(blk, 17), crate::DocPos::at(blk, 22), |f| {
            f.link = Some("https://example.com/?a=\"b\"".to_string());
        });

        let md = crate::ExportFormat::Markdown.render(&doc);
        assert!(md.contains("[**site**](<https://example.com/x>)"), "markdown link:\n{md}");
        let html = crate::ExportFormat::Html.render(&doc);
        assert!(html.contains("<a href=\"https://example.com/x\">"), "html link:\n{html}");
        assert!(html.contains("&quot;"), "href quote escaped:\n{html}");

        let bytes = export_docx(&doc);
        let xml = String::from_utf8_lossy(&bytes).into_owned();
        assert!(xml.contains("<w:hyperlink"), "docx hyperlink element:\n{xml}");
        assert!(xml.contains("TargetMode=\"External\""), "docx hyperlink rel:\n{xml}");
        let back = import_docx(&bytes, "imp")?;
        let idx = back.blocks.iter().position(|b| b.plain_text().starts_with("see the site"));
        assert!(idx.is_some(), "linked para");
        let idx = idx.unwrap_or(0);
        assert_eq!(back.link_at(crate::DocPos::at(idx, 9)).as_deref(), Some("https://example.com/x"), "docx link round-trips");
        assert_eq!(back.link_at(crate::DocPos::at(idx, 18)).as_deref(), Some("https://example.com/?a=\"b\""));

        // HTML import keeps <a> destinations (and drops href-less anchors to plain text).
        let doc = import_html("<p><a href=\"https://a.b/c\">A</a> <a>nohref</a></p>", "imp")?;
        assert_eq!(doc.link_at(crate::DocPos::at(0, 0)).as_deref(), Some("https://a.b/c"));
        assert_eq!(doc.link_at(crate::DocPos::at(0, 3)), None);
        Ok(())
    }

    #[test]
    fn docx_exports_a_real_toc_field() -> Result<(), crate::CoreError> {
        let mut doc = rich_doc()?;
        doc.insert_toc_after(1, crate::TocBlock { max_level: 2, show_page_numbers: true });
        let xml = String::from_utf8_lossy(&export_docx(&doc)).into_owned();
        assert!(xml.contains("TOC \\o \"1-2\""), "TOC field instruction:\n{xml}");
        assert!(xml.contains("w:styleId=\"TOC1\""), "TOC1 style defined");
        assert!(xml.contains("Overview"), "cached entries present");
        // Import degrades gracefully: the instruction is suppressed, entries become body/TOC paras.
        let back = import_docx(&export_docx(&doc), "imp")?;
        assert!(!back.blocks.iter().map(|b| b.plain_text()).collect::<Vec<_>>().join("\n").contains("TOC \\o"), "instruction never imports as text");
        Ok(())
    }

    #[test]
    fn docx_export_strips_xml_forbidden_controls() -> Result<(), crate::CoreError> {
        let mut doc = rich_doc()?;
        doc.push_paragraph("body", "before\u{1}after\u{7f}")?;
        let bytes = export_docx(&doc);
        let entries = zip_entries(&bytes);
        let document_xml = zip_read(&entries, "word/document.xml").unwrap_or_default();
        let xml = String::from_utf8_lossy(document_xml).into_owned();
        assert!(xml.contains("beforeafter"), "control stripped, text kept:\n{xml}");
        assert!(!xml.contains('\u{1}'), "raw control never reaches document.xml");
        Ok(())
    }

    #[test]
    fn html_import_builds_typed_blocks() -> Result<(), crate::CoreError> {
        let html = "<h1>Report</h1><p>one <strong>two</strong></p><pre>fn x() {}</pre>\
                    <ul><li>first</li><li>second</li></ul><ol><li>alpha</li></ol>\
                    <table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>";
        let doc = import_html(html, "imp")?;
        let kinds: Vec<&str> = doc.blocks.iter().map(|b| match &b.kind {
            BlockKind::Code(_) => "code",
            BlockKind::Table(_) => "table",
            _ => "para",
        }).collect();
        assert!(kinds.contains(&"code"), "{kinds:?}");
        assert!(kinds.contains(&"table"), "{kinds:?}");
        assert_eq!(doc.title, "Report");
        let bold = doc.blocks.iter().any(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => runs.iter().any(|r| r.text == "two" && r.format.bold),
            _ => false,
        });
        assert!(bold);
        // Google Docs' web-page export uses real list elements: their markers survive as typed lists.
        let list_of = |text: &str| {
            doc.blocks
                .iter()
                .position(|b| b.plain_text() == text)
                .map(|idx| doc.effective_list_kind(idx))
        };
        assert_eq!(list_of("first"), Some(ListKind::Bullet));
        assert_eq!(list_of("second"), Some(ListKind::Bullet));
        assert_eq!(list_of("alpha"), Some(ListKind::Decimal));
        Ok(())
    }

    #[test]
    fn html_import_keeps_images_entities_spans_and_table_shape() -> Result<(), crate::CoreError> {
        // 1x1 transparent PNG as a data URL (the Google Docs web-page shape).
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let html = format!(
            "<!-- a > b --><p>a&nbsp;b &copy; &mdash; caf&eacute;</p>\
             <p><strong>outer<strong>inner</strong> still</strong> plain</p>\
             <p><span style=\"color:#ff0000; font-weight:bold\">red</span> normal</p>\
             <p><a href=\"https://x.test/?a=1&copy;=2\">link</a></p>\
             <figure><img src=\"data:image/png;base64,{png_b64}\" alt=\"5 > 3 &eacute;\"><figcaption>dot</figcaption></figure>\
             <hr>\
             <blockquote><p>quoted para</p></blockquote>\
             <table><tr><td>a\nb</td><td>c\td</td></tr><tr><td>only</td></tr></table>\
             <table><tr><td colspan=\"2\"><p>line1</p><p>line2</p></td><td>x<br>y</td></tr></table>"
        );
        let doc = import_html(&html, "imp")?;
        let texts: Vec<String> = doc.blocks.iter().map(|b| b.plain_text()).collect();
        let all = texts.join("\n");
        assert!(all.contains("a\u{a0}b © — café"), "named entities decode: {texts:?}");
        // Nested identical format: text after the inner close stays bold.
        let bold_run = doc.blocks.iter().flat_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => runs.to_vec(),
            _ => Vec::new(),
        }).find(|r| r.text.contains("still"));
        assert!(bold_run.is_some(), "still run");
        if let Some(bold_run) = bold_run {
            assert!(bold_run.format.bold, "outer strong survives inner close");
        }
        let red_run = doc.blocks.iter().flat_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => runs.to_vec(),
            _ => Vec::new(),
        }).find(|r| r.text == "red");
        assert!(red_run.is_some(), "red run");
        if let Some(red_run) = red_run {
            assert_eq!(red_run.format.text_rgb, Some(0xFF0000), "span colour survives");
            assert!(red_run.format.bold, "span font-weight survives");
        }
        // The image and divider import as typed blocks, in place.
        let image_at = doc.blocks.iter().position(|b| matches!(b.kind, BlockKind::Image(_)));
        assert!(image_at.is_some(), "image block");
        let image_at = image_at.unwrap_or(0);
        assert!(matches!(doc.blocks[image_at].kind, BlockKind::Image(ref img) if !img.asset_bytes.is_empty() && img.alt_text == "5 > 3 é"), "quoted > and named entities in attributes survive");
        assert!(!all.contains("-->"), "comment contents do not leak as text: {texts:?}");
        let link_run = doc.blocks.iter().flat_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => runs.to_vec(),
            _ => Vec::new(),
        }).find(|r| r.text == "link");
        assert!(matches!(link_run.as_ref().map(|r| r.format.link.as_deref()), Some(Some("https://x.test/?a=1©=2"))), "href entities decode: {link_run:?}");
        assert!(doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::Divider)), "hr imports as divider");
        // The blockquote paragraph keeps the quote style.
        let quoted = doc.blocks.iter().find(|b| b.plain_text().contains("quoted para"));
        assert!(quoted.is_some(), "quote block");
        if let Some(quoted) = quoted {
            assert_eq!(quoted.style.as_str(), "quote");
        }
        // Cell newlines/tabs no longer reshape the table; the ragged row pads blank.
        let table = doc.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Table(t) => Some(t.clone()),
            _ => None,
        });
        assert!(table.is_some(), "table block");
        if let Some(table) = table {
            assert_eq!((table.rows, table.cols), (2, 2));
            assert_eq!(table.cell_text(0), "a\nb");
            assert_eq!(table.cell_text(1), "c\td");
            assert_eq!(table.cell_text(3), "", "unprovided cell is blank, not a placeholder");
            assert!(!table.header_row, "no <th> in source, no header row");
        }
        // Google-Docs-style cells: <p> paragraphs and <br> are line breaks, not glue.
        let tables: Vec<_> = doc.blocks.iter().filter_map(|b| match &b.kind {
            BlockKind::Table(t) => Some(t.clone()),
            _ => None,
        }).collect();
        assert_eq!(tables.len(), 2, "both tables import");
        assert_eq!(tables[1].cell_text(0), "line1\nline2", "cell paragraphs join with a newline");
        assert_eq!(tables[1].cell_text(1), "", "the colspan hole is a blank cell");
        assert_eq!(tables[1].cell_text(2), "x\ny", "the following cell stays in column 3");
        Ok(())
    }

    #[test]
    fn docx_header_fldsimple_page_fields_become_tokens() -> Result<(), crate::CoreError> {
        // Word writes simple fields as <w:fldSimple w:instr=" PAGE ">cached</w:fldSimple>:
        // the cached number is replaced by the token and following text survives; NUMPAGES
        // must be recognised before PAGE (it contains it).
        let document = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>"#;
        let footer = r#"<?xml version="1.0"?><w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:tbl><w:tr><w:tc><w:p><w:r><w:t>L</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t> of </w:t></w:r><w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>9</w:t></w:r></w:fldSimple></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>R</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:ftr>"#;
        let bytes = zip_store(&[
            ("word/document.xml", document.as_bytes()),
            ("word/footer1.xml", footer.as_bytes()),
        ]);
        let doc = import_docx(&bytes, "imp")?;
        assert_eq!(doc.header_footer.footer.left, "L");
        assert_eq!(doc.header_footer.footer.center, "{page} of {total}");
        assert_eq!(doc.header_footer.footer.right, "R");
        Ok(())
    }

    #[test]
    fn docx_page_breaks_land_before_the_following_block() -> Result<(), crate::CoreError> {
        // <w:br w:type="page"/> ends the current paragraph: the break belongs before the
        // NEXT paragraph, and a picture paragraph's pageBreakBefore travels to the figure.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&10u32.to_be_bytes());
        png.extend_from_slice(&10u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let document = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body><w:p><w:r><w:t>End</w:t><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p><w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:drawing><pic:pic><pic:blipFill><a:blip r:embed="rId5"/></pic:blipFill></pic:pic></w:drawing></w:r></w:p></w:body></w:document>"#;
        let rels = r#"<Relationships><Relationship Id="rId5" Target="media/image1.png"/></Relationships>"#;
        let bytes = zip_store(&[
            ("word/document.xml", document.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("word/media/image1.png", &png),
        ]);
        let doc = import_docx(&bytes, "imp")?;
        let para_break = |text: &str| {
            doc.blocks.iter().find(|b| b.plain_text() == text).and_then(|b| match &b.kind {
                BlockKind::Paragraph { page_break_before, .. } => Some(*page_break_before),
                _ => None,
            })
        };
        assert_eq!(para_break("End"), Some(false), "the break ends End, it does not precede it");
        assert_eq!(para_break("Next"), Some(true), "the break precedes Next");
        let image = doc.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Image(img) => Some(img.clone()),
            _ => None,
        });
        assert!(matches!(image, Some(ref img) if img.page_break_before), "the figure keeps its pageBreakBefore: {image:?}");
        Ok(())
    }

    #[test]
    fn docx_gridspan_pads_the_spanned_hole() -> Result<(), crate::CoreError> {
        // A gridSpan=2 cell occupies two grid columns: the spanned hole imports blank so
        // the following cell (and every later row) stays in its own column.
        let cell = |text: &str| format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
        let wide = "<w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p><w:r><w:t>wide</w:t></w:r></w:p></w:tc>";
        let document = format!(
            r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr>{wide}{}</w:tr><w:tr>{}{}{}</w:tr></w:tbl></w:body></w:document>"#,
            cell("x"),
            cell("a"),
            cell("b"),
            cell("c"),
        );
        let bytes = zip_store(&[("word/document.xml", document.as_bytes())]);
        let doc = import_docx(&bytes, "imp")?;
        let table = doc.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Table(t) => Some(t.clone()),
            _ => None,
        });
        assert!(matches!(table, Some(ref t) if t.cols == 3), "three grid columns: {table:?}");
        if let Some(table) = table {
            assert_eq!(table.cell_text(0), "wide");
            assert_eq!(table.cell_text(1), "", "spanned hole is blank");
            assert_eq!(table.cell_text(2), "x");
            assert_eq!(table.cell_text(3), "a");
            assert_eq!(table.cell_text(4), "b");
            assert_eq!(table.cell_text(5), "c");
        }
        Ok(())
    }

    #[test]
    fn docx_import_reads_word_numbering_into_typed_lists() -> Result<(), crate::CoreError> {
        let numbering = r#"<?xml version="1.0"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
            <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
            <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
            <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
        </w:numbering>"#;
        let document = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>bullet item</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>numbered item</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let bytes = zip_store(&[
            ("word/document.xml", document.as_bytes()),
            ("word/numbering.xml", numbering.as_bytes()),
        ]);
        let doc = import_docx(&bytes, "imp")?;
        assert_eq!(doc.effective_list_kind(0), ListKind::Bullet);
        assert_eq!(doc.effective_list_kind(1), ListKind::Decimal);
        assert!(
            matches!(&doc.blocks[1].kind, BlockKind::Paragraph { indent_level: 1, .. }),
            "a level-1 item keeps its indent"
        );
        Ok(())
    }

    #[test]
    fn docx_import_scales_images_into_the_page_budget() -> Result<(), crate::CoreError> {
        // A PNG header (sniffing reads IHDR only) describing a 2 000 × 20 000 image: far taller
        // than any page. `sniff_image` only needs the first 24 bytes; decode is not exercised.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&2_000u32.to_be_bytes());
        png.extend_from_slice(&20_000u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let document = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body><w:p><w:r><w:drawing><wp:docPr descr="Fish &amp;amp; Chips"/><pic:pic><pic:blipFill><a:blip r:embed="rId5"/></pic:blipFill></pic:pic></w:drawing></w:r></w:p></w:body></w:document>"#;
        let rels = r#"<Relationships><Relationship Id="rId5" Target="media/image1.png"/></Relationships>"#;
        let bytes = zip_store(&[
            ("word/document.xml", document.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("word/media/image1.png", &png),
        ]);
        let doc = import_docx(&bytes, "imp")?;
        let image = doc.blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Image(image) => Some(image),
            _ => None,
        });
        assert!(image.is_some(), "the embedded image imports as a figure");
        let Some(image) = image else { return Ok(()) };
        let setup = doc.page_setup;
        assert!(image.display_width_pt > 0.0 && image.display_width_pt <= setup.content_width_pt());
        assert!(
            image.display_height_pt > 0.0
                && image.display_height_pt <= (setup.content_height_pt() - 24.0).max(120.0),
            "a tall image is scaled to the page: {}pt",
            image.display_height_pt
        );
        let ratio = image.display_height_pt / image.display_width_pt.max(1.0);
        assert!((ratio - 10.0).abs() < 0.2, "aspect is kept: {ratio}");
        assert_eq!(image.alt_text, "Fish &amp; Chips", "alt text unescapes exactly once");
        Ok(())
    }

    /// Builds one framed Snappy chunk holding a literal-only block with a protobuf payload:
    /// field 1 = "Hello Pages", field 2 = "Second line".
    fn pages_fixture() -> Vec<u8> {
        let mut payload = vec![0x0A, 11];
        payload.extend_from_slice(b"Hello Pages");
        payload.extend_from_slice(&[0x12, 11]);
        payload.extend_from_slice(b"Second line");
        let mut block = Vec::new();
        // varint uncompressed length
        block.push(payload.len() as u8);
        // literal tag: len-1 in bits 2.. : for len<=60, tag = (len-1)<<2
        assert!(payload.len() <= 60);
        block.push(((payload.len() - 1) as u8) << 2);
        block.extend_from_slice(&payload);
        let mut chunk = vec![0x00u8];
        let body_len = block.len() + 4;
        chunk.extend_from_slice(&(body_len as u32).to_le_bytes()[..3]);
        chunk.extend_from_slice(&[0, 0, 0, 0]); // stream checksum placeholder
        chunk.extend_from_slice(&block);
        // wrap in a ZIP (stored) as Index/Document.iwa
        zip_store(&[("Index/Document.iwa", &chunk)])
    }

    #[test]
    fn pages_text_extraction() -> Result<(), crate::CoreError> {
        let lines = extract_pages_text(&pages_fixture())?;
        assert!(lines.contains(&"Hello Pages".to_string()), "{lines:?}");
        assert!(lines.contains(&"Second line".to_string()), "{lines:?}");
        assert!(extract_pages_text(b"not a zip").is_err());
        Ok(())
    }

    #[test]
    fn snappy_literal_and_copy_decode() {
        // "abcabcabc": literal "abc" then copy(3, len 6) via copy-1 tag (type 01):
        // len field (6-4)=2 in bits 2..4, offset 3 split: high bits in tag, low byte next.
        let mut block = vec![9u8]; // uncompressed len
        block.push(0b0000_1000); // literal len 3
        block.extend_from_slice(b"abc");
        block.push(0b0000_0010 << 1 | 0b01); // copy1: len code 2 -> len 6
        block.push(3); // offset low byte (high bits zero)
        // Recompute: tag byte = (offset_high<<5) | ((copy_len-4)<<2) | 1
        block[5] = ((6 - 4) as u8) << 2 | 1;
        assert_eq!(snappy_decode(&block, 0).as_deref(), Some(b"abcabcabc".as_slice()));
    }

    #[test]
    fn hostile_lengths_fail_as_corrupt_not_abort() {
        // Snappy preamble claiming 2^35 bytes from a 6-byte block: rejected, never allocated.
        assert_eq!(snappy_decode(&[0xFF, 0xFF, 0xFF, 0xFF, 0x7F], 0), None);
        // A PDF truncated immediately after the `stream` keyword has no data region.
        assert!(pdf_streams(b"%PDF-1.4\nstream").is_empty());
        assert!(pdf_streams(b"%PDF-1.4\nstream\r").is_empty());
        // A framed IWA chunk whose protobuf length varint is u64::MAX: no overflow wrap.
        let mut framed = vec![0x01u8, 0x10, 0x00, 0x00]; // type 1, chunk len 16
        framed.extend_from_slice(&[0xFF; 16]);
        let _ = extract_pages_text(&framed); // any Result is fine; a panic/abort is not

        // A FlateDecode stream whose compressed bytes end in 0x0A (some stream in every
        // ~128 foreign PDFs): only the one separator EOL before `endstream` may be
        // stripped, or the zlib trailer loses a data byte and the page's text vanishes.
        use std::io::Write as _;
        let mut payload = b"BT (hello) Tj ET".to_vec();
        let compressed = loop {
            let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            let _ = enc.write_all(&payload); // writing to a Vec cannot fail
            let out = enc.finish().unwrap_or_default();
            if out.last() == Some(&b'\n') {
                break out;
            }
            payload.push(33 + (payload.len() % 90) as u8);
            assert!(payload.len() < 10_000, "some padding puts the Adler byte at 0x0A");
        };
        let mut pdf = format!("<< /Filter /FlateDecode /Length {} >>\nstream\n", compressed.len()).into_bytes();
        pdf.extend_from_slice(&compressed);
        pdf.extend_from_slice(b"\nendstream");
        assert_eq!(pdf_streams(&pdf), vec![payload], "the stream inflates intact");
    }
}
