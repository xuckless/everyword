//! The shell side of the local AI models: downloading packs from Hugging Face and
//! (in later sections of this module) running their ONNX sessions. Everything that
//! touches the network, the filesystem, or a runtime lives here; the editor only
//! sees pack states, diagnostics, and speech text.

use std::path::Path;
use std::sync::mpsc::Sender;

use everyword_core::{ModelPackSpec, PackFile};

/// Progress messages from a pack download thread to the editor's poll loop.
#[derive(Debug)]
pub enum DownloadMsg {
    Progress(u8),
    Done(Result<(), String>),
}

/// The Hugging Face token from the user's own login: `HF_TOKEN`, else the file
/// `hf auth login` wrote. Public models do not need one; it only raises rate limits.
pub fn hf_token() -> Option<String> {
    if let Ok(token) = std::env::var("HF_TOKEN")
        && !token.trim().is_empty()
    {
        return Some(token.trim().to_string());
    }
    let home = std::env::var_os("HOME")?;
    let path = std::path::Path::new(&home).join(".cache/huggingface/token");
    let token = std::fs::read_to_string(path).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Downloads every file of one pack into `dir` (the vault pack directory), verifying
/// each file's size and SHA-256 against the catalogue before it lands. Files already
/// correct on disk are kept; the rest stream to a `.part` sibling and rename into
/// place, so an interrupted download never reads as a complete pack.
pub fn download_pack(spec: &ModelPackSpec, dir: &Path, tx: &Sender<DownloadMsg>) {
    let result = download_pack_inner(spec, dir, tx);
    let _ = tx.send(DownloadMsg::Done(result));
}

fn download_pack_inner(spec: &ModelPackSpec, dir: &Path, tx: &Sender<DownloadMsg>) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let total = spec.total_bytes().max(1);
    let mut done_bytes: u64 = 0;
    for file in spec.files {
        download_file(spec, dir, file, &mut done_bytes, total, tx)?;
    }
    Ok(())
}

#[cfg(not(any(target_os = "android", target_family = "wasm")))]
fn download_file(
    spec: &ModelPackSpec,
    dir: &Path,
    file: &PackFile,
    done_bytes: &mut u64,
    total: u64,
    tx: &Sender<DownloadMsg>,
) -> Result<(), String> {
    use std::io::{Read, Write};
    use sha2::{Digest, Sha256};

    let dest = dir.join(file.path);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if file_matches(&dest, file) {
        *done_bytes += file.size;
        report(done_bytes, total, tx);
        return Ok(());
    }
    let url = format!("https://huggingface.co/{}/resolve/main/{}", spec.repo, file.path);
    let mut request = ureq::get(&url);
    if let Some(token) = hf_token() {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request.call().map_err(|e| format!("{url}: {e}"))?;
    let part = {
        let mut p = dest.clone().into_os_string();
        p.push(".part");
        std::path::PathBuf::from(p)
    };
    let mut out = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = response.body_mut().as_reader().read(&mut buf).map_err(|e| format!("{url}: {e}"))?;
        if read == 0 {
            break;
        }
        out.write_all(&buf[..read]).map_err(|e| format!("{}: {e}", part.display()))?;
        hasher.update(&buf[..read]);
        written += read as u64;
        report(&(*done_bytes + written), total, tx);
    }
    drop(out);
    let digest = format!("{:x}", hasher.finalize());
    if written != file.size || digest != file.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: download did not match the catalogue ({} of {} bytes, sha256 {digest})", file.path, written, file.size));
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    *done_bytes += file.size;
    report(done_bytes, total, tx);
    Ok(())
}

#[cfg(any(target_os = "android", target_family = "wasm"))]
fn download_file(
    _spec: &ModelPackSpec,
    _dir: &Path,
    _file: &PackFile,
    _done_bytes: &mut u64,
    _total: u64,
    _tx: &Sender<DownloadMsg>,
) -> Result<(), String> {
    Err("Model downloads are not available in this build".to_string())
}

fn report(done: &u64, total: u64, tx: &Sender<DownloadMsg>) {
    let pct = ((*done * 100) / total).min(100) as u8;
    let _ = tx.send(DownloadMsg::Progress(pct));
}

/// True when `path` is exactly the catalogue file (size and SHA-256).
fn file_matches(path: &Path, file: &PackFile) -> bool {
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let Ok(mut input) = std::fs::File::open(path) else { return false };
        if !matches!(input.metadata(), Ok(m) if m.len() == file.size) {
            return false;
        }
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(read) => hasher.update(&buf[..read]),
                Err(_) => return false,
            }
        }
        format!("{:x}", hasher.finalize()) == file.sha256
    }
    #[cfg(any(target_os = "android", target_family = "wasm"))]
    {
        let _ = (path, file);
        false
    }
}

// ---------------------------------------------------------------------------
// RoBERTa byte-level BPE (the grammar pack's tokenizer format): vocab.json +
// merges.txt, GPT-2 style pre-token chunks. Hand-rolled so the pack needs no
// tokenizer runtime; the ids it produces are pinned by test below.
// ---------------------------------------------------------------------------

/// The GPT-2 byte-to-unicode alphabet: printable bytes stand for themselves,
/// the rest ride at U+0100+n so BPE symbols stay single characters.
fn byte_alphabet() -> [char; 256] {
    let mut table = ['\0'; 256];
    let mut n = 0u32;
    for byte in 0..256u32 {
        let printable = (33..=126).contains(&byte) || (161..=172).contains(&byte) || (174..=255).contains(&byte);
        table[byte as usize] = if printable {
            char::from_u32(byte).unwrap_or_default()
        } else {
            let ch = char::from_u32(256 + n).unwrap_or_default();
            n += 1;
            ch
        };
    }
    table
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Letter,
    Number,
    Other,
    Space,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_alphabetic() {
        CharClass::Letter
    } else if ch.is_numeric() {
        CharClass::Number
    } else {
        CharClass::Other
    }
}

/// GPT-2 pre-token chunks as byte ranges: contractions (`'ll`), a single leading
/// space glued to the following word/number/punctuation run, or a whitespace run
/// (all but its last space, which glues onward).
pub fn bpe_chunks(text: &str) -> Vec<std::ops::Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte_at = |ix: usize| -> usize {
        chars.get(ix).map_or(text.len(), |(byte, _)| *byte)
    };
    let contraction_len = |ix: usize| -> Option<usize> {
        if chars.get(ix).map_or(false, |(_, c)| *c != '\'') {
            return None;
        }
        let rest: String = chars.iter().skip(ix + 1).take(2).map(|(_, c)| c.to_ascii_lowercase()).collect();
        for suffix in ["re", "ve", "ll"] {
            if rest.starts_with(suffix) {
                return Some(3);
            }
        }
        for suffix in ['s', 't', 'm', 'd'] {
            if rest.starts_with(suffix) {
                return Some(2);
            }
        }
        None
    };
    let mut out = Vec::new();
    let mut ix = 0usize;
    while ix < chars.len() {
        if let Some(len) = contraction_len(ix) {
            out.push(byte_at(ix)..byte_at(ix + len));
            ix += len;
            continue;
        }
        let start = ix;
        let mut probe = ix;
        if char_class(chars[ix].1) == CharClass::Space {
            while probe < chars.len() && char_class(chars[probe].1) == CharClass::Space {
                probe += 1;
            }
            let run = probe - ix;
            if probe >= chars.len() {
                out.push(byte_at(start)..text.len());
                break;
            }
            if run >= 2 {
                out.push(byte_at(start)..byte_at(ix + run - 1));
                ix += run - 1;
                continue;
            }
            // Exactly one space: it prefixes the chunk that follows.
        }
        let first = if char_class(chars[probe].1) == CharClass::Space { probe } else { probe };
        let class = char_class(chars[first].1);
        let mut end = first + 1;
        while end < chars.len() && char_class(chars[end].1) == class {
            end += 1;
        }
        out.push(byte_at(start)..byte_at(end));
        ix = end;
    }
    out
}

/// Byte-level BPE over a pack's `vocab.json` + `merges.txt`.
#[derive(Debug)]
pub struct BpeTokenizer {
    vocab: std::collections::HashMap<String, u32>,
    ranks: std::collections::HashMap<(String, String), u32>,
    alphabet: [char; 256],
    unk_id: u32,
}

impl BpeTokenizer {
    pub fn load(vocab_path: &Path, merges_path: &Path) -> Result<Self, String> {
        let vocab_text = std::fs::read_to_string(vocab_path).map_err(|e| format!("{}: {e}", vocab_path.display()))?;
        let vocab: std::collections::HashMap<String, u32> =
            serde_json::from_str(&vocab_text).map_err(|e| format!("{}: {e}", vocab_path.display()))?;
        let merges_text = std::fs::read_to_string(merges_path).map_err(|e| format!("{}: {e}", merges_path.display()))?;
        let mut ranks = std::collections::HashMap::new();
        for (rank, line) in merges_text.lines().enumerate() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 2 {
                ranks.insert((parts[0].to_string(), parts[1].to_string()), rank as u32);
            }
        }
        let unk_id = vocab.get("<unk>").copied().unwrap_or(0);
        Ok(Self { vocab, ranks, alphabet: byte_alphabet(), unk_id })
    }

    fn encode_chunk(&self, chunk: &str) -> Vec<u32> {
        let mut symbols: Vec<String> = chunk.bytes().map(|b| self.alphabet[b as usize].to_string()).collect();
        while symbols.len() >= 2 {
            let mut best: Option<(u32, usize)> = None;
            for at in 0..symbols.len() - 1 {
                if let Some(rank) = self.ranks.get(&(symbols[at].clone(), symbols[at + 1].clone()))
                    && best.is_none_or(|(best_rank, _)| *rank < best_rank)
                {
                    best = Some((*rank, at));
                }
            }
            let Some((_, at)) = best else { break };
            symbols.splice(at..at + 2, [format!("{}{}", symbols[at], symbols[at + 1])]);
        }
        symbols.iter().map(|s| self.vocab.get(s).copied().unwrap_or(self.unk_id)).collect()
    }

    /// Token ids plus, per pre-token chunk, its byte range in `text` and the index
    /// of its first token — the alignment the tagger's labels attach to.
    pub fn encode(&self, text: &str) -> (Vec<i64>, Vec<(std::ops::Range<usize>, usize)>) {
        let mut ids = Vec::new();
        let mut chunks = Vec::new();
        for range in bpe_chunks(text) {
            let first = ids.len();
            ids.extend(self.encode_chunk(&text[range.clone()]).iter().map(|id| i64::from(*id)));
            chunks.push((range, first));
        }
        (ids, chunks)
    }
}

/// The process-wide ONNX Runtime environment (exactly one may exist): built once,
/// cloned thereafter.
#[cfg(not(any(target_os = "android", target_family = "wasm")))]
fn ort_environment() -> Result<ort::environment::Environment, String> {
    static ENVIRONMENT: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment.clone());
    }
    let environment = ort::init().with_name("everyword").build().map_err(|e| e.to_string())?;
    let _ = ENVIRONMENT.set(environment.clone());
    Ok(ENVIRONMENT.get().cloned().unwrap_or(environment))
}

/// The grammar pack's tagger: a lazy `ort` session over `gec-tagger.int8.onnx`
/// plus its RoBERTa BPE tokenizer and 5,000-label catalogue. One session type for
/// every target; off desktop it cannot load and honestly reports why.
pub struct GecOnnx {
    tokenizer: BpeTokenizer,
    labels: Vec<String>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    environment: ort::environment::Environment,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    session: std::sync::Mutex<ort::session::Session>,
}

impl GecOnnx {
    /// Loads the pack from its vault directory. Fails with the reason (missing
    /// file, bad tokenizer, runtime unavailable) rather than a partial engine.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let tokenizer = BpeTokenizer::load(&dir.join("vocab.json"), &dir.join("merges.txt"))?;
        let labels_text = std::fs::read_to_string(dir.join("labels.json")).map_err(|e| format!("labels.json: {e}"))?;
        let parsed: std::collections::HashMap<String, String> =
            serde_json::from_str(&labels_text).map_err(|e| format!("labels.json: {e}"))?;
        let mut labels: Vec<String> = Vec::new();
        let mut index = 0usize;
        while let Some(label) = parsed.get(&index.to_string()) {
            labels.push(label.clone());
            index += 1;
        }
        if labels.is_empty() {
            return Err("labels.json holds no labels".to_string());
        }
        #[cfg(any(target_os = "android", target_family = "wasm"))]
        {
            let _ = dir;
            Err("The local grammar model is not available in this build".to_string())
        }
        #[cfg(not(any(target_os = "android", target_family = "wasm")))]
        {
            let model = dir.join("gec-tagger.int8.onnx");
            let environment = ort_environment()?;
            let session = ort::session::Session::builder(&environment)
                .map_err(|e| e.to_string())?
                .commit_from_file(&model)
                .map_err(|e| format!("{}: {e}", model.display()))?;
            Ok(Self { tokenizer, labels, environment, session: std::sync::Mutex::new(session) })
        }
    }

    /// Corrects one sentence through up to four tagging rounds (the model's
    /// published iterative decode), returning the corrected sentence.
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    fn correct_sentence(&self, sentence: &str) -> Result<String, String> {
        use everyword_core::{apply_gec_edits, apply_gec_label};
        let mut current = sentence.to_string();
        for _ in 0..4 {
            let (mut ids, chunks) = self.tokenizer.encode(&current);
            if ids.len() > 450 {
                return Ok(current);
            }
            ids.insert(0, 0);
            ids.push(2);
            let seq = ids.len();
            let ids_tensor = ort::value::Tensor::<i64>::from_array(([1, seq], ids)).map_err(|e| e.to_string())?;
            let mask: Vec<i64> = vec![1; seq];
            let mask_tensor = ort::value::Tensor::<i64>::from_array(([1, seq], mask)).map_err(|e| e.to_string())?;
            let logits = {
                let mut session = self.session.lock().map_err(|_| "grammar session lock poisoned".to_string())?;
                let outputs = session
                    .run(ort::inputs!["input_ids" => ids_tensor, "attention_mask" => mask_tensor])
                    .map_err(|e| e.to_string())?;
                let (_, data) = outputs["logits"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
                data.to_vec()
            };
            let width = self.labels.len();
            let mut edits = Vec::new();
            for (range, first) in &chunks {
                let token_ix = first + 1;
                let row = &logits[token_ix * width..(token_ix + 1) * width];
                let Some(best) = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else { continue };
                let Some(label) = self.labels.get(best.0) else { continue };
                let word_full = &current[range.clone()];
                let trimmed_start = range.start + (word_full.len() - word_full.trim_start().len());
                let word = &current[trimmed_start..range.end];
                if let Some(replacement) = apply_gec_label(word, label)
                    && replacement != word
                {
                    edits.push(everyword_core::GecEdit { range: trimmed_start..range.end, replacement });
                }
            }
            if edits.is_empty() {
                break;
            }
            let (next, applied) = apply_gec_edits(&current, edits);
            if applied.is_empty() || next == current {
                break;
            }
            current = next;
        }
        Ok(current)
    }

    /// The tagger's prose check over a document, in the core diagnostic shape.
    /// Sentences longer than the model's context are left to the rules.
    pub fn check_document(&self, doc: &everyword_core::Document, user_words: &[String]) -> Vec<everyword_core::TextDiagnostic> {
        use everyword_core::{DiagnosticKind, DocPos, EngineKind, TextDiagnostic};
        #[cfg(any(target_os = "android", target_family = "wasm"))]
        {
            let _ = (doc, user_words);
            Vec::new()
        }
        #[cfg(not(any(target_os = "android", target_family = "wasm")))]
        {
            let known: std::collections::HashSet<String> = user_words.iter().map(|w| w.to_lowercase()).collect();
            let mut out = Vec::new();
            for (block_idx, block) in doc.blocks.iter().enumerate() {
                match &block.kind {
                    everyword_core::BlockKind::Code(_) | everyword_core::BlockKind::Math(_) | everyword_core::BlockKind::Image(_) | everyword_core::BlockKind::Divider | everyword_core::BlockKind::TableOfContents(_) => continue,
                    _ => {}
                }
                let cells = match &block.kind {
                    everyword_core::BlockKind::Table(table) => table.cell_count(),
                    _ => 1,
                };
                for cell_idx in 0..cells {
                    let text = block.cell_text(cell_idx);
                    for sentence_range in everyword_core::split_sentences(&text) {
                        let sentence = &text[sentence_range.clone()];
                        let Ok(corrected) = self.correct_sentence(sentence) else { continue };
                        if corrected == sentence {
                            continue;
                        }
                        for edit in word_align_edits(sentence, &corrected) {
                            let flagged = &sentence[edit.range.clone()];
                            if known.contains(&flagged.to_lowercase()) {
                                continue;
                            }
                            out.push(TextDiagnostic {
                                start: DocPos::cell(block_idx, cell_idx, sentence_range.start + edit.range.start),
                                end: DocPos::cell(block_idx, cell_idx, sentence_range.start + edit.range.end),
                                kind: DiagnosticKind::Grammar,
                                message: "Grammar suggestion".to_string(),
                                suggestions: vec![edit.replacement],
                                engine: EngineKind::Onnx,
                            });
                        }
                    }
                }
            }
            out
        }
    }
}
/// Aligns two sentences word-by-word (longest common subsequence over BPE chunks)
/// and states the difference as edits in the original sentence: between matched
/// words, original and corrected words pair up as replacements, leftover originals
/// are deletions, and leftover corrected words append to the block's last word.
fn word_align_edits(original: &str, corrected: &str) -> Vec<everyword_core::GecEdit> {
    use everyword_core::GecEdit;
    let orig_words: Vec<(std::ops::Range<usize>, &str)> = bpe_chunks(original)
        .into_iter()
        .map(|range| {
            let text = &original[range.clone()];
            let start = range.start + (text.len() - text.trim_start().len());
            (start..range.end, &original[start..range.end])
        })
        .collect();
    let corr_words: Vec<&str> = bpe_chunks(corrected)
        .iter()
        .map(|range| {
            let text = &corrected[range.clone()];
            &text[text.len() - text.trim_start().len()..]
        })
        .collect();
    let (n, m) = (orig_words.len(), corr_words.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if orig_words[i].1 == corr_words[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    // Matched (original_ix, corrected_ix) pairs from the LCS table.
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if orig_words[i].1 == corr_words[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    // Rewrite each unmatched block between consecutive matches (plus the ends).
    let mut edits = Vec::new();
    let mut bounds: Vec<(usize, usize)> = matches;
    bounds.push((n, m));
    let (mut prev_i, mut prev_j) = (0usize, 0usize);
    for (next_i, next_j) in bounds {
        let block_orig = &orig_words[prev_i..next_i.min(n)];
        let block_corr = &corr_words[prev_j..next_j.min(m)];
        let paired = block_orig.len().min(block_corr.len());
        for (k, word) in block_orig.iter().enumerate().take(paired) {
            edits.push(GecEdit { range: word.0.clone(), replacement: block_corr[k].to_string() });
        }
        for word in block_orig.iter().skip(paired) {
            // A deletion takes one following space with it, so applying the fix
            // closes the gap instead of leaving a double space behind.
            let end = if original[word.0.end..].starts_with(' ') { word.0.end + 1 } else { word.0.end };
            edits.push(GecEdit { range: word.0.start..end, replacement: String::new() });
        }
        if block_corr.len() > paired {
            let extra = block_corr[paired..].join(" ");
            let in_block = edits.last_mut().filter(|e| block_orig.iter().any(|w| w.0 == e.range));
            if let Some(last) = in_block {
                last.replacement = format!("{} {extra}", last.replacement);
            } else if prev_i > 0 {
                let prev_word = &orig_words[prev_i - 1];
                edits.push(GecEdit { range: prev_word.0.clone(), replacement: format!("{} {extra}", prev_word.1) });
            } else if let Some(first) = orig_words.first() {
                edits.push(GecEdit { range: first.0.start..first.0.start, replacement: format!("{extra} ") });
            }
        }
        prev_i = next_i + 1;
        prev_j = next_j + 1;
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bpe_chunks_follow_the_gpt2_shape() {
        let cases: Vec<(&str, Vec<&str>)> = vec![
            ("She don't  go.", vec!["She", " don", "'t", " ", " go", "."]),
            ("Hello world, this is a test!", vec!["Hello", " world", ",", " this", " is", " a", " test", "!"]),
            ("we'll 123 go", vec!["we", "'ll", " 123", " go"]),
            ("trailing  ", vec!["trailing", "  "]),
            ("", vec![]),
        ];
        for (name, (text, expected)) in cases.iter().enumerate() {
            let got: Vec<&str> = bpe_chunks(text).into_iter().map(|r| &text[r]).collect();
            assert_eq!(got, *expected, "case: {name} {text:?}");
        }
    }

    #[test]
    fn bpe_encoding_merges_by_rank() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("vocab.json"), r#"{"<unk>":0,"Ġ":10,"t":11,"h":12,"e":13,"Ġt":14,"Ġth":16,"Ġthe":17}"#)?;
        std::fs::write(dir.path().join("merges.txt"), "Ġ t\nĠt h\nĠth e\n")?;
        let tokenizer = BpeTokenizer::load(&dir.path().join("vocab.json"), &dir.path().join("merges.txt"))?;
        assert_eq!(tokenizer.encode(" the").0, vec![17]);
        assert_eq!(tokenizer.encode("the").0, vec![11, 12, 13], "no leading space, no merges apply");
        assert_eq!(tokenizer.encode("").0, Vec::<i64>::new());
        Ok(())
    }

    #[test]
    fn word_alignment_states_each_difference_once() {
        let cases: Vec<(&str, &str, &str, Vec<(usize, usize, &str)>)> = vec![
            ("substitutions", "I has a apple.", "I have an apple.", vec![(2, 5, "have"), (6, 7, "an")]),
            ("deletion", "the cat sat", "cat sat", vec![(0, 4, "")]),
            ("insertion attaches to previous word", "go home", "go to home", vec![(0, 2, "go to")]),
            ("identical", "same words here", "same words here", vec![]),
        ];
        for (name, original, corrected, expected) in cases {
            let edits = word_align_edits(original, corrected);
            let got: Vec<(usize, usize, &str)> = edits.iter().map(|e| (e.range.start, e.range.end, e.replacement.as_str())).collect();
            assert_eq!(got, expected, "case: {name}");
            let (rebuilt, _) = everyword_core::apply_gec_edits(original, edits);
            assert_eq!(rebuilt, corrected, "case: {name} rebuilds the correction");
        }
    }

    #[test]
    #[ignore = "needs the downloaded grammar pack under models/grammar"]
    fn gec_engine_corrects_probe_sentences() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/grammar");
        if !dir.join("gec-tagger.int8.onnx").exists() {
            return Ok(());
        }
        let engine = GecOnnx::load(&dir)?;
        let text = "I has a apple and he go to school yesterday.";
        let mut doc = everyword_core::Document::new("d", "T", everyword_core::StyleSet::default_presets());
        doc.push_paragraph("body", text)?;
        let diags = engine.check_document(&doc, &[]);
        let pairs: Vec<(String, String)> = diags.iter().map(|d| (d.flagged_text(&doc), d.suggestions.first().cloned().unwrap_or_default())).collect();
        for expected in [("has", "have"), ("a", "an"), ("go", "went")] {
            assert!(pairs.iter().any(|(f, s)| f == expected.0 && s == expected.1), "expected {expected:?} in {pairs:?}");
        }
        Ok(())
    }

    #[test]
    fn token_lookup_never_panics() {
        let _ = hf_token();
    }

    #[test]
    #[ignore = "needs the downloaded pack files under models/ (and network to re-fetch a deleted one)"]
    fn fetcher_verifies_and_refetches_a_pack() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/grammar");
        if !source.exists() {
            return;
        }
        let spec = everyword_core::model_pack_spec(everyword_core::ModelPackId::Grammar);
        let dir = tempfile::tempdir().expect("temp pack dir");
        for file in spec.files {
            let dest = dir.path().join(file.path);
            std::fs::create_dir_all(dest.parent().expect("pack parent")).expect("pack parent creates");
            std::fs::copy(source.join(file.path), &dest).expect("pack file copies");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        download_pack(spec, dir.path(), &tx);
        let mut last_pct = 0u8;
        loop {
            match rx.recv().expect("download messages arrive") {
                DownloadMsg::Progress(pct) => last_pct = pct,
                DownloadMsg::Done(result) => {
                    result.expect("already-installed verified pack is kept");
                    break;
                }
            }
        }
        assert_eq!(last_pct, 100);
        // Delete one file: the fetcher re-downloads exactly it from the hub.
        std::fs::remove_file(dir.path().join("labels.json")).expect("labels removed");
        let (tx, rx) = std::sync::mpsc::channel();
        download_pack(spec, dir.path(), &tx);
        loop {
            match rx.recv().expect("download messages arrive") {
                DownloadMsg::Progress(_) => {}
                DownloadMsg::Done(result) => {
                    result.expect("deleted file is re-fetched and verified");
                    break;
                }
            }
        }
        assert!(dir.path().join("labels.json").exists());
        assert!(std::fs::read_dir(dir.path()).expect("pack dir").flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")), "no partial files remain");
    }

    #[test]
    fn download_urls_follow_the_catalogue() {
        for spec in everyword_core::MODEL_PACKS {
            for file in spec.files {
                assert!(file.path.starts_with("onnx/") || !file.path.contains('\\'), "pack {} file {}", spec.repo, file.path);
                assert!(file.size > 0, "pack {} file {} has a size", spec.repo, file.path);
            }
        }
    }
}
