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

/// Streams a download body to `out`, hashing as it goes, and aborts the moment the body
/// passes the catalogue `limit`: a wrong or hostile stream must stop at its declared size,
/// not fill the disk before the after-the-fact size check ever runs.
#[cfg(not(any(target_os = "android", target_family = "wasm")))]
fn stream_bounded(
    reader: &mut dyn std::io::Read,
    out: &mut impl std::io::Write,
    hasher: &mut sha2::Sha256,
    limit: u64,
    done_before: u64,
    total: u64,
    tx: &Sender<DownloadMsg>,
) -> Result<u64, String> {
    use sha2::Digest as _;
    let mut written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if read == 0 {
            break;
        }
        written += read as u64;
        if written > limit {
            return Err(format!("stream exceeded the catalogue size ({written} > {limit} bytes)"));
        }
        out.write_all(&buf[..read]).map_err(|e| format!("write: {e}"))?;
        hasher.update(&buf[..read]);
        report(&(done_before + written), total, tx);
    }
    Ok(written)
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
    // Bounded waits: a stalled connection fails instead of wedging the pack in
    // Downloading forever (per-read budget, so a slow-but-alive transfer still finishes).
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_per_read(Some(std::time::Duration::from_secs(30)))
            .build(),
    );
    let mut request = agent.get(&url);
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
    let written = match stream_bounded(
        &mut response.body_mut().as_reader(),
        &mut out,
        &mut hasher,
        file.size,
        *done_bytes,
        total,
        tx,
    ) {
        Ok(written) => written,
        Err(e) => {
            drop(out);
            let _ = std::fs::remove_file(&part);
            return Err(format!("{}: {e}", file.path));
        }
    };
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
        if chars.get(ix).is_some_and(|(_, c)| *c != '\'') {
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
        let first = probe;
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
            let mut best_rank: Option<u32> = None;
            for at in 0..symbols.len() - 1 {
                if let Some(rank) = self.ranks.get(&(symbols[at].clone(), symbols[at + 1].clone()))
                    && best_rank.is_none_or(|b| *rank < b)
                {
                    best_rank = Some(*rank);
                }
            }
            let Some(rank) = best_rank else { break };
            // Merge every occurrence of the best pair in one left-to-right pass (the
            // canonical BPE step, same segmentation as merging one at a time): a long
            // repetitive chunk halves per round instead of rescanning per merge.
            let mut merged: Vec<String> = Vec::with_capacity(symbols.len());
            let mut iter = symbols.into_iter().peekable();
            while let Some(left) = iter.next() {
                let pairs = iter
                    .peek()
                    .is_some_and(|right| self.ranks.get(&(left.clone(), right.clone())) == Some(&rank));
                if pairs {
                    let right = iter.next().unwrap_or_default();
                    merged.push(format!("{left}{right}"));
                } else {
                    merged.push(left);
                }
            }
            symbols = merged;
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
    _environment: ort::environment::Environment,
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
            Ok(Self { tokenizer, labels, _environment: environment, session: std::sync::Mutex::new(session) })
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

// ---------------------------------------------------------------------------
// The voice pack's Unigram tokenizer (tokenizer.json): pocket-tts text
// normalization as an ordered rule table read from the file, then a Viterbi
// search over piece scores. The structural regexes in the pack's normalizer
// become named rules; unknown regexes are skipped, never misapplied.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum NormRule {
    /// Replace every char in the set with the content (runs collapsed when set).
    Fold { chars: std::collections::HashSet<char>, content: String, collapse_runs: bool, classes: CharClasses },
    Str(String, String),
    ColonOrPunctToCommaSpace,
    StripPunctBeforeTerminator,
    CollapseSpaces,
    TrimTrailingQuotes,
    DropTrailingApostropheAfterPunct,
    CapitalizeFirst,
    AppendPeriodIfAlphanumeric,
}

#[derive(Debug, Clone, Default)]
struct CharClasses {
    control: bool,
    space: bool,
}

fn parse_char_class(pattern: &str) -> Option<(std::collections::HashSet<char>, CharClasses, bool)> {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Tok {
        Ch(char),
        Cc,
        Space,
        Escaped(char),
    }
    let inner = pattern.strip_prefix('[')?;
    let (inner, collapse_runs) = if let Some(stripped) = inner.strip_suffix("]+") {
        (stripped, true)
    } else {
        (inner.strip_suffix(']')?, false)
    };
    let chars: Vec<char> = inner.chars().collect();
    let mut tokens: Vec<Tok> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                'p' => {
                    let mut j = i + 2;
                    let mut name = String::new();
                    while j < chars.len() && chars[j] != '}' {
                        name.push(chars[j]);
                        j += 1;
                    }
                    if name == "Cc" {
                        tokens.push(Tok::Cc);
                    }
                    i = j + 1;
                    continue;
                }
                's' => tokens.push(Tok::Space),
                escaped => tokens.push(Tok::Escaped(escaped)),
            }
            i += 2;
            continue;
        }
        tokens.push(Tok::Ch(ch));
        i += 1;
    }
    let mut set = std::collections::HashSet::new();
    let mut classes = CharClasses::default();
    for token in &tokens {
        match token {
            Tok::Ch(c) | Tok::Escaped(c) => {
                set.insert(*c);
            }
            Tok::Cc => classes.control = true,
            Tok::Space => classes.space = true,
        }
    }
    // Ranges: an unescaped '-' between two plain chars expands a-b.
    for triple in tokens.windows(3) {
        if let [Tok::Ch(lo), Tok::Ch('-'), Tok::Ch(hi)] = triple
            && (*lo as u32) < (*hi as u32)
            && (*hi as u32) - (*lo as u32) < 0x300
        {
            for code in *lo as u32..=*hi as u32 {
                if let Some(ch) = char::from_u32(code) {
                    set.insert(ch);
                }
            }
        }
    }
    Some((set, classes, collapse_runs))
}

fn norm_rule(pattern: &serde_json::Value, content: &str) -> Option<NormRule> {
    if let Some(text) = pattern.get("String").and_then(|v| v.as_str()) {
        return Some(NormRule::Str(text.to_string(), content.to_string()));
    }
    let regex = pattern.get("Regex")?.as_str()?;
    if regex.starts_with('[') && let Some((chars, classes, collapse_runs)) = parse_char_class(regex) {
        return Some(NormRule::Fold { chars, content: content.to_string(), collapse_runs, classes });
    }
    let rule = if regex.contains("(?<!\\S):") {
        NormRule::ColonOrPunctToCommaSpace
    } else if regex.starts_with("(?:") {
        NormRule::StripPunctBeforeTerminator
    } else if regex == "\\s+" {
        NormRule::CollapseSpaces
    } else if regex == "\"+$" {
        NormRule::TrimTrailingQuotes
    } else if regex.contains("(?<=[.!?,;])") {
        NormRule::DropTrailingApostropheAfterPunct
    } else if regex.starts_with('^') && regex.chars().count() == 2 {
        NormRule::CapitalizeFirst
    } else if regex.contains("Alphabetic") {
        NormRule::AppendPeriodIfAlphanumeric
    } else {
        return None;
    };
    Some(rule)
}

fn apply_norm_rule(text: &str, rule: &NormRule) -> String {
    match rule {
        NormRule::Fold { chars, content, collapse_runs, classes } => {
            let mut out = String::new();
            let mut in_run = false;
            for ch in text.chars() {
                let hit = chars.contains(&ch) || (classes.control && ch.is_control()) || (classes.space && ch.is_whitespace());
                if hit {
                    if !(*collapse_runs && in_run) {
                        out.push_str(content);
                    }
                    in_run = true;
                } else {
                    out.push(ch);
                    in_run = false;
                }
            }
            out
        }
        NormRule::Str(from, to) => text.replace(from.as_str(), to.as_str()),
        NormRule::ColonOrPunctToCommaSpace => {
            let chars: Vec<char> = text.chars().collect();
            let mut out = String::new();
            for (ix, ch) in chars.iter().enumerate() {
                let punct = ";()".contains(*ch);
                let colon_edge = *ch == ':' && (ix == 0 || chars[ix - 1].is_whitespace() || ix + 1 >= chars.len() || chars[ix + 1].is_whitespace());
                if punct || colon_edge {
                    out.push_str(", ");
                } else {
                    out.push(*ch);
                }
            }
            out
        }
        NormRule::StripPunctBeforeTerminator => {
            const PUNCT: &str = "!()*,-./:;<=>?[\\]^_`{|}~";
            let chars: Vec<char> = text.chars().collect();
            let mut remove = vec![false; chars.len()];
            for ix in 0..chars.len() {
                if chars[ix] != '.' && chars[ix] != ',' {
                    continue;
                }
                let mut j = ix;
                while j > 0 {
                    let prev = chars[j - 1];
                    let is_dollar_after_digit = prev == '$' && j >= 2 && chars[j - 2].is_ascii_digit();
                    if is_dollar_after_digit || !(prev.is_whitespace() || PUNCT.contains(prev)) {
                        break;
                    }
                    j -= 1;
                    remove[j] = true;
                }
            }
            chars.iter().zip(remove).filter(|(_, drop)| !*drop).map(|(ch, _)| *ch).collect()
        }
        NormRule::CollapseSpaces => text.split_whitespace().collect::<Vec<_>>().join(" "),
        NormRule::TrimTrailingQuotes => text.trim_end_matches('"').to_string(),
        NormRule::DropTrailingApostropheAfterPunct => {
            let mut out = text.to_string();
            if out.ends_with('\'') && out.len() >= 2 && ".!?,;".contains(out[..out.len() - 1].chars().last().unwrap_or_default()) {
                out.pop();
            }
            out
        }
        NormRule::CapitalizeFirst => {
            let mut chars = text.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => text.to_string(),
            }
        }
        NormRule::AppendPeriodIfAlphanumeric => {
            if text.chars().last().is_some_and(|c| c.is_alphanumeric()) {
                format!("{text}.")
            } else {
                text.to_string()
            }
        }
    }
}

/// Sentence preparation before tokenizing: collapse whitespace, capitalize
/// the first letter, ensure terminal punctuation. (No space-padding for short
/// prompts: the exported graph speaks them cleaner unpadded.)
pub fn prepare_tts_text(text: &str) -> String {
    let mut out = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        return out;
    }
    let mut chars = out.chars();
    if let Some(first) = chars.next() {
        out = first.to_uppercase().chain(chars).collect();
    }
    if !out.ends_with(['.', '!', '?', '…']) {
        out.push('.');
    }
    out
}

/// The voice pack's tokenizer: normalization rules + Unigram pieces.
#[derive(Debug)]
pub struct UnigramTokenizer {
    rules: Vec<NormRule>,
    pieces: std::collections::HashMap<String, (u32, f32)>,
    byte_ids: [Option<u32>; 256],
    unk_id: u32,
    max_piece_chars: usize,
}

impl UnigramTokenizer {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let root: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut rules = Vec::new();
        if let Some(normalizers) = root["normalizer"]["normalizers"].as_array() {
            for entry in normalizers {
                let content = entry["content"].as_str().unwrap_or("");
                if let Some(rule) = norm_rule(&entry["pattern"], content) {
                    // The capitalize rules arrive as one row per letter; keep one.
                    if matches!(rule, NormRule::CapitalizeFirst) && rules.iter().any(|r| matches!(r, NormRule::CapitalizeFirst)) {
                        continue;
                    }
                    rules.push(rule);
                }
            }
        }
        let mut pieces = std::collections::HashMap::new();
        let mut byte_ids = [None; 256];
        let mut max_piece_chars = 1usize;
        if let Some(vocab) = root["model"]["vocab"].as_array() {
            for (id, item) in vocab.iter().enumerate() {
                let piece = item[0].as_str().unwrap_or("");
                let score = item[1].as_f64().unwrap_or(0.0) as f32;
                max_piece_chars = max_piece_chars.max(piece.chars().count());
                if let Some(hex) = piece.strip_prefix("<0x").and_then(|s| s.strip_suffix('>'))
                    && let Ok(byte) = u8::from_str_radix(hex, 16)
                {
                    byte_ids[byte as usize] = Some(id as u32);
                }
                pieces.insert(piece.to_string(), (id as u32, score));
            }
        }
        if pieces.is_empty() {
            return Err(format!("{}: empty unigram vocabulary", path.display()));
        }
        Ok(Self { rules, pieces, byte_ids, unk_id: 0, max_piece_chars })
    }

    /// Normalizes (the pack's own rules, in file order), applies metaspace
    /// (▁ for spaces, prepended), then Viterbi-segments into piece ids.
    pub fn encode(&self, text: &str) -> Vec<i64> {
        let mut normalized = text.to_string();
        for rule in &self.rules {
            normalized = apply_norm_rule(&normalized, rule);
        }
        let metaspace: String = std::iter::once('▁').chain(normalized.chars().map(|c| if c == ' ' { '▁' } else { c })).collect();
        self.encode_pieces(&metaspace)
    }

    fn encode_pieces(&self, text: &str) -> Vec<i64> {
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        // best[ix] = (score, prev_ix, emitted ids for the last piece)
        let mut best: Vec<Option<(f32, usize, Vec<i64>)>> = vec![None; n + 1];
        best[0] = Some((0.0, 0, Vec::new()));
        for start in 0..n {
            let Some((score, _, _)) = best[start].clone() else { continue };
            let mut piece = String::new();
            let mut matched = false;
            for end in start + 1..=(start + self.max_piece_chars).min(n) {
                piece.push(chars[end - 1]);
                if let Some((id, piece_score)) = self.pieces.get(&piece) {
                    matched = true;
                    let candidate = score + piece_score;
                    if best[end].as_ref().is_none_or(|(current, _, _)| candidate > *current) {
                        best[end] = Some((candidate, start, vec![i64::from(*id)]));
                    }
                }
            }
            if !matched {
                // Byte fallback: one penalty piece per UTF-8 byte, else <unk>.
                let mut buf = [0u8; 4];
                let encoded = chars[start].encode_utf8(&mut buf);
                let bytes = encoded.as_bytes();
                let mut ids = Vec::new();
                for byte in bytes {
                    match self.byte_ids[usize::from(*byte)] {
                        Some(id) => ids.push(i64::from(id)),
                        None => ids.push(i64::from(self.unk_id)),
                    }
                }
                let candidate = score - 20.0 * bytes.len() as f32;
                let end = start + 1;
                if best[end].as_ref().is_none_or(|(current, _, _)| candidate > *current) {
                    best[end] = Some((candidate, start, ids));
                }
            }
        }
        let mut out = Vec::new();
        let mut at = n;
        while at > 0 {
            match &best[at] {
                Some((_, prev, ids)) => {
                    let mut segment = ids.clone();
                    segment.reverse();
                    out.extend(segment);
                    at = *prev;
                }
                None => {
                    out.push(i64::from(self.unk_id));
                    at -= 1;
                }
            }
        }
        out.reverse();
        out
    }
}

/// A tiny deterministic gaussian source for the flow head's noise (the pack
/// samples with temperature 0.3; the seed only needs to vary between calls).
struct NoiseRng(u64);

impl NoiseRng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn gaussian(&mut self) -> f32 {
        // Box–Muller, one sample per pair of uniforms (the sine half is dropped).
        let u1 = ((self.next_u64() >> 40) as f32 + 1.0) / ((1 << 24) as f32 + 2.0);
        let u2 = (self.next_u64() >> 40) as f32 / (1 << 24) as f32;
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
    }
}

/// One present/past K-V tensor: (shape, data) copies carried between calls.
type KvTensors = Vec<(Vec<i64>, Vec<f32>)>;

/// The voice pack: Phonon flow model + Mimi decoder + its Unigram tokenizer and
/// default voice latents, loaded lazily from the vault pack directory.
pub struct PhononTts {
    tokenizer: UnigramTokenizer,
    voice: Vec<f32>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    flow: std::sync::Mutex<ort::session::Session>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    decoder: std::sync::Mutex<ort::session::Session>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    _environment: ort::environment::Environment,
}

impl PhononTts {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let tokenizer = UnigramTokenizer::load(&dir.join("tokenizer.json"))?;
        let voice_bytes = std::fs::read(dir.join("voices/default.bin")).map_err(|e| format!("voices/default.bin: {e}"))?;
        if voice_bytes.len() % 4 != 0 || voice_bytes.is_empty() {
            return Err("voices/default.bin: not float32 latents".to_string());
        }
        let flat: Vec<f32> = voice_bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        // The file is [1, 512, frames]; the graph wants [1, frames, 512].
        let frames = flat.len() / 512;
        let mut voice = vec![0.0f32; flat.len()];
        for frame in 0..frames {
            for dim in 0..512 {
                voice[frame * 512 + dim] = flat[dim * frames + frame];
            }
        }
        #[cfg(any(target_os = "android", target_family = "wasm"))]
        {
            let _ = dir;
            Err("The neural voice pack is not available in this build".to_string())
        }
        #[cfg(not(any(target_os = "android", target_family = "wasm")))]
        {
            let environment = ort_environment()?;
            let flow_model = dir.join("onnx/model_int8.onnx");
            let flow = ort::session::Session::builder(&environment)
                .map_err(|e| e.to_string())?
                .commit_from_file(&flow_model)
                .map_err(|e| format!("{}: {e}", flow_model.display()))?;
            let decoder_model = dir.join("onnx/mimi_decoder_int8.onnx");
            let decoder = ort::session::Session::builder(&environment)
                .map_err(|e| e.to_string())?
                .commit_from_file(&decoder_model)
                .map_err(|e| format!("{}: {e}", decoder_model.display()))?;
            Ok(Self { tokenizer, voice, flow: std::sync::Mutex::new(flow), decoder: std::sync::Mutex::new(decoder), _environment: environment })
        }
    }

    /// Synthesizes `text` to a complete 24 kHz WAV. The flow model speaks
    /// whole multi-sentence chunks far better than isolated sentences, so the
    /// text is grouped into ~40-word chunks (broken at sentence ends) and each
    /// chunk is synthesized in one prompting.
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    pub fn synthesize_wav(&self, text: &str) -> Result<Vec<u8>, String> {
        let mut pcm: Vec<f32> = Vec::new();
        let mut chunk = String::new();
        let mut chunk_words = 0usize;
        let mut chunks: Vec<String> = Vec::new();
        for range in everyword_core::split_sentences(text) {
            let sentence = text[range].trim();
            let words = sentence.split_whitespace().count();
            if chunk_words > 0 && chunk_words + words > 40 {
                chunks.push(std::mem::take(&mut chunk));
                chunk_words = 0;
            }
            if !chunk.is_empty() {
                chunk.push(' ');
            }
            chunk.push_str(sentence);
            chunk_words += words;
        }
        if !chunk.trim().is_empty() {
            chunks.push(chunk);
        }
        for chunk in chunks.into_iter().take(200) {
            let prepared = prepare_tts_text(&chunk);
            if prepared.trim().is_empty() {
                continue;
            }
            let frames = self.synthesize_sentence(&prepared)?;
            let decoded = self.decode_frames(&frames)?;
            pcm.extend(decoded);
        }
        if pcm.is_empty() {
            return Err("Nothing to synthesize".to_string());
        }
        Ok(encode_wav(&pcm, 24_000))
    }

    #[cfg(any(target_os = "android", target_family = "wasm"))]
    pub fn synthesize_wav(&self, _text: &str) -> Result<Vec<u8>, String> {
        Err("The neural voice pack is not available in this build".to_string())
    }

    /// One sentence of flow-model latents (32-dim frames at 12.5 fps), following
    /// the exported graph's contract: prompt once with text + voice, then step
    /// 8 frames at a time carrying KV presents and the last latent only.
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    fn synthesize_sentence(&self, sentence: &str) -> Result<Vec<f32>, String> {
        use ort::value::Tensor;
        let ids = self.tokenizer.encode(sentence);
        let voice_frames = self.voice.len() / 512;
        let layer_count = 6usize;
        let mut rng = NoiseRng(seed_from_clock());
        let noise = |rng: &mut NoiseRng| -> Vec<f32> { (0..8 * 32).map(|_| rng.gaussian() * 0.3f32.sqrt()).collect() };
        let empty_kv = |len: usize| -> KvTensors {
            (0..layer_count).flat_map(|_| vec![(vec![1i64, 8, len as i64, 64], Vec::new()), (vec![1i64, 8, len as i64, 64], Vec::new())]).collect()
        };
        let run = |flow: &mut ort::session::Session,
                   input_ids: Vec<i64>,
                   prompt: Vec<f32>,
                   prompt_frames: usize,
                   past_audio: Vec<f32>,
                   kv: &KvTensors,
                   positions: Vec<i64>,
                   mask_len: usize,
                   rng: &mut NoiseRng|
         -> Result<(Vec<f32>, Vec<f32>, KvTensors), String> {
            let mut inputs: Vec<(std::borrow::Cow<'_, str>, ort::session::SessionInputValue<'_>)> = Vec::new();
            let ids_tensor = Tensor::<i64>::from_array((vec![1, input_ids.len() as i64], input_ids)).map_err(|e| e.to_string())?;
            inputs.push(("input_ids".into(), ids_tensor.into()));
            let prompt_tensor = Tensor::<f32>::from_array((vec![1, prompt_frames as i64, 512], prompt)).map_err(|e| e.to_string())?;
            inputs.push(("audio_prompt_latents".into(), prompt_tensor.into()));
            let mask_tensor = Tensor::<i64>::from_array((vec![1, mask_len as i64], vec![1i64; mask_len])).map_err(|e| e.to_string())?;
            inputs.push(("attention_mask".into(), mask_tensor.into()));
            let pos_tensor = Tensor::<i64>::from_array((vec![1, positions.len() as i64], positions)).map_err(|e| e.to_string())?;
            inputs.push(("position_ids".into(), pos_tensor.into()));
            let past_frames = past_audio.len() / 32;
            let past_tensor = Tensor::<f32>::from_array((vec![1, past_frames as i64, 32], past_audio)).map_err(|e| e.to_string())?;
            inputs.push(("past_key_values.audio_latents".into(), past_tensor.into()));
            let noise_tensor = Tensor::<f32>::from_array((vec![1, 8, 32], noise(rng))).map_err(|e| e.to_string())?;
            inputs.push(("noise".into(), noise_tensor.into()));
            for (layer, pair) in kv.chunks(2).enumerate() {
                for (suffix, (shape, data)) in ["key", "value"].into_iter().zip(pair.iter()) {
                    let tensor = Tensor::<f32>::from_array((shape.clone(), data.clone())).map_err(|e| e.to_string())?;
                    inputs.push((format!("past_key_values.{layer}.{suffix}").into(), tensor.into()));
                }
            }
            let outputs = flow.run(inputs).map_err(|e| e.to_string())?;
            let (_, latents) = outputs["audio_latents"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            let (_, eos) = outputs["eos_logits"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            let mut presents = Vec::new();
            for layer in 0..layer_count {
                for suffix in ["key", "value"] {
                    let name = format!("present.{layer}.{suffix}");
                    let (_shape, data) = outputs[name.as_str()].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
                    // Present K/V are [1, 8, sequence, 64]; derive sequence from the data.
                    presents.push((vec![1, 8, (data.len() / 512) as i64, 64], data.to_vec()));
                }
            }
            Ok((latents.to_vec(), eos.to_vec(), presents))
        };
        let mut flow = self.flow.lock().map_err(|_| "voice session lock poisoned".to_string())?;
        let text_len = ids.len();
        let prompt_len = voice_frames + 8;
        let (latents, eos, mut kv) = run(
            &mut flow,
            ids,
            self.voice.clone(),
            voice_frames,
            Vec::new(),
            &empty_kv(0),
            (0..(text_len + prompt_len) as i64).collect(),
            text_len + prompt_len,
            &mut rng,
        )?;
        let mut frames: Vec<f32> = latents;
        let mut total = text_len + prompt_len;
        let frames_after_eos = if sentence.split_whitespace().count() <= 4 { 3 } else { 1 };
        let mut keep_frames = usize::MAX;
        if let Some(at) = eos.iter().position(|logit| *logit > 4.0) {
            keep_frames = at + frames_after_eos;
        }
        while keep_frames == usize::MAX {
            let last_latent = frames[frames.len().saturating_sub(32)..].to_vec();
            let (latents, eos, presents) = run(
                &mut flow,
                Vec::new(),
                Vec::new(),
                0,
                last_latent,
                &kv,
                (total as i64..(total + 8) as i64).collect(),
                total + 8,
                &mut rng,
            )?;
            kv = presents;
            total += 8;
            let new_frames = &latents[latents.len().saturating_sub(8 * 32)..];
            if let Some(at) = eos.iter().position(|logit| *logit > 4.0) {
                let base = frames.len() / 32;
                keep_frames = keep_frames.min(base + at + frames_after_eos);
                frames.extend_from_slice(new_frames);
                break;
            }
            frames.extend_from_slice(new_frames);
            if frames.len() / 32 > 1500 {
                break;
            }
        }
        frames.truncate(keep_frames.min(frames.len() / 32) * 32);
        Ok(frames)
    }

    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    fn decode_frames(&self, frames: &[f32]) -> Result<Vec<f32>, String> {
        use ort::value::Tensor;
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        let frame_count = frames.len() / 32;
        let latents = Tensor::<f32>::from_array((vec![1, frame_count as i64, 32], frames.to_vec())).map_err(|e| e.to_string())?;
        let count = Tensor::<i64>::from_array((vec![1], vec![frame_count as i64])).map_err(|e| e.to_string())?;
        let mut decoder = self.decoder.lock().map_err(|_| "voice decoder lock poisoned".to_string())?;
        let outputs = decoder
            .run(ort::inputs!["audio_latents" => latents, "num_frames" => count])
            .map_err(|e| e.to_string())?;
        let (_, audio) = outputs["audio_values"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let (_, lengths) = outputs["audio_lengths"].try_extract_tensor::<i64>().map_err(|e| e.to_string())?;
        let take = lengths.first().copied().unwrap_or(audio.len() as i64).clamp(0, audio.len() as i64) as usize;
        Ok(audio[..take].to_vec())
    }
}

fn seed_from_clock() -> u64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9E37_79B9);
    nanos ^ (std::process::id() as u64).wrapping_mul(0x2545_F491_4F6C_DD1D) | 1
}

/// Encodes mono float PCM as a 16-bit WAV (the shape every OS player accepts).
pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    let data_len = (samples.len() * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        out.extend_from_slice(&((clamped * i16::MAX as f32) as i16).to_le_bytes());
    }
    out
}


// ---------------------------------------------------------------------------
// The dictation pack: Moonshine streaming encoder + merged decoder (q8).
// Decoding feeds the full prefix each step with empty KV pasts (the export's
// no-cache branch); utterances are short, so the quadratic cost is invisible
// and there is no cache state to get wrong.
// ---------------------------------------------------------------------------

/// Decodes a WAV (PCM16/float, any channel count/rate) to mono 16 kHz f32 —
/// the dictation model's exact input. Tolerant of recorder headers whose
/// final sizes were never written (a killed recorder): chunk sizes clamp to
/// the bytes actually present.
pub fn decode_wav_to_16k(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".to_string());
    }
    let mut channels = 1u16;
    let mut sample_rate = 16_000u32;
    let mut bits = 16u16;
    let mut float = false;
    let mut data: &[u8] = &[];
    let mut ix = 12usize;
    while ix + 8 <= bytes.len() {
        let id = &bytes[ix..ix + 4];
        let size = u32::from_le_bytes(bytes[ix + 4..ix + 8].try_into().unwrap_or_default()) as usize;
        let body_start = ix + 8;
        let body_end = (body_start + size).min(bytes.len());
        match id {
            b"fmt " => {
                if body_end - body_start >= 16 {
                    let fmt = &bytes[body_start..body_start + 16];
                    float = u16::from_le_bytes([fmt[0], fmt[1]]) == 3;
                    channels = u16::from_le_bytes([fmt[2], fmt[3]]).max(1);
                    sample_rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap_or_default());
                    bits = u16::from_le_bytes([fmt[14], fmt[15]]);
                }
            }
            b"data" => data = &bytes[body_start..body_end],
            _ => {}
        }
        ix = body_start + size + (size % 2);
    }
    if data.is_empty() {
        return Err("WAV holds no audio".to_string());
    }
    let channels = channels as usize;
    let mut samples: Vec<f32> = Vec::new();
    if float && bits == 32 {
        for chunk in data.chunks_exact(4 * channels) {
            let sum: f32 = chunk.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).sum();
            samples.push(sum / channels as f32);
        }
    } else {
        for chunk in data.chunks_exact(2 * channels) {
            let sum: i32 = chunk.as_chunks::<2>().0.iter().map(|c| i32::from(i16::from_le_bytes([c[0], c[1]]))).sum();
            samples.push(sum as f32 / channels as f32 / i16::MAX as f32);
        }
    }
    if sample_rate == 16_000 || sample_rate == 0 {
        return Ok(samples);
    }
    // Linear-interpolation resample to 16 kHz (dictation utterances are short).
    let ratio = 16_000f64 / sample_rate as f64;
    let out_len = (samples.len() as f64 * ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let at = i as f64 / ratio;
        let lo = at.floor() as usize;
        let hi = (lo + 1).min(samples.len() - 1);
        let frac = (at - lo as f64) as f32;
        out.push(samples[lo] * (1.0 - frac) + samples[hi] * frac);
    }
    Ok(out)
}

/// Joins Moonshine piece ids back to text: `▁` is a space, `<0xXX>` pieces are
/// raw bytes to reassemble, specials are dropped.
fn decode_moonshine_pieces(ids: &[u32], vocab: &std::collections::HashMap<u32, String>) -> String {
    let mut out = String::new();
    let mut bytes: Vec<u8> = Vec::new();
    let flush = |bytes: &mut Vec<u8>, out: &mut String| {
        if !bytes.is_empty() {
            out.push_str(&String::from_utf8_lossy(bytes));
            bytes.clear();
        }
    };
    for id in ids {
        let Some(piece) = vocab.get(id) else { continue };
        if let Some(hex) = piece.strip_prefix("<0x").and_then(|s| s.strip_suffix('>')) {
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                bytes.push(byte);
            }
            continue;
        }
        flush(&mut bytes, &mut out);
        match piece.as_str() {
            "<s>" | "</s>" | "<unk>" | "<pad>" => {}
            _ => out.push_str(&piece.replace('▁', " ")),
        }
    }
    flush(&mut bytes, &mut out);
    out.trim().to_string()
}

/// The offline dictation pack: encoder + merged decoder sessions and the
/// tokenizer vocabulary (decode only — the model emits ids directly).
pub struct MoonshineStt {
    vocab: std::collections::HashMap<u32, String>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    encoder: std::sync::Mutex<ort::session::Session>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    decoder: std::sync::Mutex<ort::session::Session>,
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    _environment: ort::environment::Environment,
}

impl MoonshineStt {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(dir.join("tokenizer.json")).map_err(|e| format!("tokenizer.json: {e}"))?;
        let root: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("tokenizer.json: {e}"))?;
        let mut vocab = std::collections::HashMap::new();
        if let Some(map) = root["model"]["vocab"].as_object() {
            for (piece, id) in map {
                if let Some(id) = id.as_u64() {
                    // Byte pieces keep their <0xXX> spelling; specials drop at decode.
                    let _ = piece;
                    vocab.insert(id as u32, piece.clone());
                }
            }
        }
        if vocab.is_empty() {
            return Err("tokenizer.json: empty vocabulary".to_string());
        }
        #[cfg(any(target_os = "android", target_family = "wasm"))]
        {
            let _ = dir;
            Err("Offline dictation is not available in this build".to_string())
        }
        #[cfg(not(any(target_os = "android", target_family = "wasm")))]
        {
            let environment = ort_environment()?;
            let load = |name: &str| -> Result<ort::session::Session, String> {
                let model = dir.join("onnx").join(name);
                ort::session::Session::builder(&environment)
                    .map_err(|e| e.to_string())?
                    .commit_from_file(&model)
                    .map_err(|e| format!("{}: {e}", model.display()))
            };
            Ok(Self {
                vocab,
                encoder: std::sync::Mutex::new(load("encoder_model_quantized.onnx")?),
                decoder: std::sync::Mutex::new(load("decoder_model_merged_quantized.onnx")?),
                _environment: environment,
            })
        }
    }

    /// Transcribes mono 16 kHz samples. The audio frontend folds samples into
    /// 5 ms frames inside the graph, so the input is zero-padded to a multiple
    /// of 80 samples first.
    pub fn transcribe(&self, samples: &[f32]) -> Result<String, String> {
        #[cfg(any(target_os = "android", target_family = "wasm"))]
        {
            let _ = samples;
            Err("Offline dictation is not available in this build".to_string())
        }
        #[cfg(not(any(target_os = "android", target_family = "wasm")))]
        {
            self.transcribe_inner(samples)
        }
    }

    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    fn transcribe_inner(&self, samples: &[f32]) -> Result<String, String> {
        use ort::value::Tensor;
        let mut padded = samples.to_vec();
        let pad = (80 - padded.len() % 80) % 80;
        padded.resize(padded.len() + pad, 0.0);
        let hidden: Vec<f32> = {
            let mut encoder = self.encoder.lock().map_err(|_| "dictation encoder lock poisoned".to_string())?;
            let input = Tensor::<f32>::from_array((vec![1, padded.len() as i64], padded)).map_err(|e| e.to_string())?;
            let outputs = encoder.run(ort::inputs!["input_values" => input]).map_err(|e| e.to_string())?;
            let (_, data) = outputs["last_hidden_state"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            data.to_vec()
        };
        let enc_len = (hidden.len() / 620) as i64;
        let mut decoder = self.decoder.lock().map_err(|_| "dictation decoder lock poisoned".to_string())?;
        let mut prefix: Vec<i64> = vec![1];
        let mut ids: Vec<u32> = Vec::new();
        for _ in 0..300 {
            let mut inputs: Vec<(std::borrow::Cow<'_, str>, ort::session::SessionInputValue<'_>)> = Vec::new();
            let ids_tensor = Tensor::<i64>::from_array((vec![1, prefix.len() as i64], prefix.clone())).map_err(|e| e.to_string())?;
            inputs.push(("input_ids".into(), ids_tensor.into()));
            let hidden_tensor = Tensor::<f32>::from_array((vec![1, enc_len, 620], hidden.clone())).map_err(|e| e.to_string())?;
            inputs.push(("encoder_hidden_states".into(), hidden_tensor.into()));
            for layer in 0..10 {
                for kind in ["decoder.key", "decoder.value", "encoder.key", "encoder.value"] {
                    let tensor = Tensor::<f32>::from_array((vec![1i64, 8, 0, 64], Vec::<f32>::new())).map_err(|e| e.to_string())?;
                    inputs.push((format!("past_key_values.{layer}.{kind}").into(), tensor.into()));
                }
            }
            let cache_tensor = Tensor::<bool>::from_array((vec![1i64], vec![false])).map_err(|e| e.to_string())?;
            inputs.push(("use_cache_branch".into(), cache_tensor.into()));
            let outputs = decoder.run(inputs).map_err(|e| e.to_string())?;
            let (_, logits) = outputs["logits"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            let vocab_size = 32768usize;
            let last = &logits[logits.len().saturating_sub(vocab_size)..];
            let Some((next, _)) = last.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else { break };
            if next == 2 {
                break;
            }
            ids.push(next as u32);
            prefix.push(next as i64);
        }
        Ok(decode_moonshine_pieces(&ids, &self.vocab))
    }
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

    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    #[test]
    fn download_stream_stops_at_the_catalogue_size() {
        use sha2::Digest as _;
        use std::io::Cursor;
        let (tx, _rx) = std::sync::mpsc::channel::<DownloadMsg>();
        let cases: [(u64, bool); 2] = [(50, false), (100, true)];
        for (limit, fits) in cases {
            let input = vec![7u8; 100];
            let mut reader = Cursor::new(input.clone());
            let mut out: Vec<u8> = Vec::new();
            let mut hasher = sha2::Sha256::new();
            let got = stream_bounded(&mut reader, &mut out, &mut hasher, limit, 0, 100, &tx);
            assert_eq!(got.is_ok(), fits, "limit {limit}");
            if fits {
                assert_eq!(out, input, "an exact-size stream lands intact");
            } else {
                assert!(out.len() < input.len(), "an oversized stream stops early, wrote {} of {}", out.len(), input.len());
            }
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
    fn bpe_encoding_a_long_repetitive_chunk_is_not_quadratic() -> Result<(), Box<dyn std::error::Error>> {
        // One-at-a-time merging rescanned a 100k chunk per merge; merging all occurrences
        // of the best pair per pass halves it per round (a->aa->aaaa: 100k -> 25k tokens).
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("vocab.json"), r#"{"a":1,"aa":2,"aaaa":3}"#)?;
        std::fs::write(dir.path().join("merges.txt"), "a a\naa aa\n")?;
        let tokenizer = BpeTokenizer::load(&dir.path().join("vocab.json"), &dir.path().join("merges.txt"))?;
        let (ids, _) = tokenizer.encode(&"a".repeat(100_000));
        assert_eq!(ids.len(), 25_000);
        assert!(ids.iter().all(|id| *id == 3));
        Ok(())
    }

    #[test]
    fn word_alignment_states_each_difference_once() {
        type EditCase = (&'static str, &'static str, &'static str, Vec<(usize, usize, &'static str)>);
        let cases: Vec<EditCase> = vec![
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
    fn tts_text_preparation_table() {
        let cases = [
            ("Hello world.", "Hello world."),
            ("hello world this is a longer sentence", "Hello world this is a longer sentence."),
            ("two\nlines   here", "Two lines here."),
            ("already punctuated!", "Already punctuated!"),
            ("", ""),
        ];
        for (text, expected) in cases {
            assert_eq!(prepare_tts_text(text), expected, "case: {text:?}");
        }
    }

    #[test]
    fn unigram_encoding_viterbi_and_byte_fallback() -> Result<(), Box<dyn std::error::Error>> {
        // A tiny unigram pack: "▁hello" beats its pieces; an uncovered char
        // falls back to byte pieces; normalization folds curly quotes.
        let dir = tempfile::tempdir()?;
        let vocab: Vec<(String, f64)> = [
            ("\u{0}<unk>", 0.0), ("▁h", -5.0), ("ello", -5.0), ("▁hello", -2.0), ("▁", -9.0),
            ("<0xE2>", -1.0), ("<0x82>", -1.0), ("<0xAC>", -1.0), ("\"", -3.0),
        ].iter().map(|(p, s)| (p.to_string(), *s)).collect();
        let mut byte_pieces: Vec<(String, f64)> = (0..256).map(|b| (format!("<0x{b:02X}>"), -50.0)).collect();
        byte_pieces.extend(vocab);
        let json = serde_json::json!({
            "normalizer": {"type": "Sequence", "normalizers": [
                {"type": "Replace", "pattern": {"Regex": "[“”]"}, "content": "\""},
                {"type": "Replace", "pattern": {"Regex": "\\s+"}, "content": " "},
            ]},
            "pre_tokenizer": {"type": "Metaspace", "replacement": "▁", "prepend_scheme": "always", "split": true},
            "model": {"type": "Unigram", "unk_id": 0, "byte_fallback": true, "vocab": byte_pieces},
        });
        let path = dir.path().join("tokenizer.json");
        std::fs::write(&path, json.to_string())?;
        let tokenizer = UnigramTokenizer::load(&path)?;
        let hello_id = tokenizer.pieces["▁hello"].0;
        assert_eq!(tokenizer.encode("hello"), vec![i64::from(hello_id)], "one best piece wins");
        assert_eq!(tokenizer.encode("“"), vec![i64::from(tokenizer.pieces["▁"].0), i64::from(tokenizer.pieces["\""].0)], "curly quote folds to straight, after the metaspace mark");
        let euro = tokenizer.encode("€");
        assert_eq!(euro.len(), 4, "metaspace plus three byte pieces, got {euro:?}");
        Ok(())
    }

    #[test]
    fn wav_encoding_is_pcm16_mono() {
        let wav = encode_wav(&[0.0, 1.0, -1.0, 0.5], 24_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 52);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap_or_default()), 24_000);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap_or_default()), 8);
        assert_eq!(i16::from_le_bytes(wav[44..46].try_into().unwrap_or_default()), 0);
        assert_eq!(i16::from_le_bytes(wav[46..48].try_into().unwrap_or_default()), i16::MAX);
        assert_eq!(i16::from_le_bytes(wav[48..50].try_into().unwrap_or_default()), -i16::MAX);
    }

    #[test]
    #[ignore = "needs the downloaded voice pack under models/tts"]
    fn phonon_synthesizes_non_silent_speech() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/tts");
        if !dir.join("onnx/model_int8.onnx").exists() {
            return Ok(());
        }
        let engine = PhononTts::load(&dir)?;
        // The Unigram port must reproduce the reference ids for this sentence.
        assert_eq!(engine.tokenizer.encode("Hello from Phonon."), vec![3248, 744, 949, 1286, 697, 860, 663]);
        let wav = engine.synthesize_wav("Hello from Phonon. This is a test.")?;
        assert!(wav.len() > 44 + 24_000 * 2 / 2, "at least half a second of audio: {} bytes", wav.len());
        let samples: Vec<i16> = wav[44..].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let rms = (samples.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / samples.len() as f64).sqrt();
        assert!(rms > 300.0, "synthesized speech is not silence (rms {rms})");
        Ok(())
    }

    #[test]
    fn wav_decoding_roundtrips_and_resamples() -> Result<(), Box<dyn std::error::Error>> {
        let samples: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let wav = encode_wav(&samples, 24_000);
        let decoded = decode_wav_to_16k(&wav)?;
        assert_eq!(decoded.len(), 1600, "24k -> 16k resample keeps duration");
        assert!((decoded[100] - samples[150]).abs() < 0.01, "sample at 100 (16k) ≈ sample at 150 (24k)");
        let same_rate = decode_wav_to_16k(&encode_wav(&samples[..1600], 16_000))?;
        assert_eq!(same_rate.len(), 1600);
        assert!(decode_wav_to_16k(b"not a wav").is_err());
        Ok(())
    }

    #[test]
    fn moonshine_pieces_decode_with_byte_fallback() {
        let vocab: std::collections::HashMap<u32, String> = [
            (1, "<s>".to_string()), (2, "</s>".to_string()),
            (10, "▁Hello".to_string()), (11, "▁world".to_string()),
            (20, "<0xE2>".to_string()), (21, "<0x82>".to_string()), (22, "<0xAC>".to_string()),
        ].into_iter().collect();
        assert_eq!(decode_moonshine_pieces(&[10, 11], &vocab), "Hello world");
        assert_eq!(decode_moonshine_pieces(&[1, 10, 20, 21, 22, 11, 2], &vocab), "Hello€ world");
    }

    #[test]
    #[ignore = "needs the downloaded tts + dictation packs under models/"]
    fn moonshine_transcribes_phonon_speech() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
        if !root.join("tts/onnx/model_int8.onnx").exists() || !root.join("stt/onnx/encoder_model_quantized.onnx").exists() {
            return Ok(());
        }
        let voice = PhononTts::load(&root.join("tts"))?;
        let wav = voice.synthesize_wav("Hello from Phonon. This is a test.")?;
        let samples = decode_wav_to_16k(&wav)?;
        let stt = MoonshineStt::load(&root.join("stt"))?;
        let text = stt.transcribe(&samples)?;
        assert!(text.to_lowercase().contains("hello"), "transcript hears the synthesized speech: {text:?}");
        assert!(text.to_lowercase().contains("test"), "transcript hears the full sentence: {text:?}");
        Ok(())
    }

    #[test]
    fn token_lookup_never_panics() {
        let _ = hf_token();
    }

    #[test]
    #[ignore = "needs the downloaded pack files under models/ (and network to re-fetch a deleted one)"]
    fn fetcher_verifies_and_refetches_a_pack() -> Result<(), Box<dyn std::error::Error>> {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/grammar");
        if !source.exists() {
            return Ok(());
        }
        let spec = everyword_core::model_pack_spec(everyword_core::ModelPackId::Grammar);
        let dir = tempfile::tempdir()?;
        for file in spec.files {
            let dest = dir.path().join(file.path);
            std::fs::create_dir_all(dest.parent().ok_or("pack parent")?)?;
            std::fs::copy(source.join(file.path), &dest)?;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        download_pack(spec, dir.path(), &tx);
        let mut last_pct = 0u8;
        loop {
            match rx.recv()? {
                DownloadMsg::Progress(pct) => last_pct = pct,
                DownloadMsg::Done(result) => {
                    if let Err(reason) = result {
                        return Err(reason.into());
                    }
                    break;
                }
            }
        }
        assert_eq!(last_pct, 100);
        // Delete one file: the fetcher re-downloads exactly it from the hub.
        std::fs::remove_file(dir.path().join("labels.json"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        download_pack(spec, dir.path(), &tx);
        loop {
            match rx.recv()? {
                DownloadMsg::Progress(_) => {}
                DownloadMsg::Done(result) => {
                    if let Err(reason) = result {
                        return Err(reason.into());
                    }
                    break;
                }
            }
        }
        assert!(dir.path().join("labels.json").exists());
        assert!(std::fs::read_dir(dir.path())?.flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")), "no partial files remain");
        Ok(())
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
