//! Writing assistance as pure data and pure rules: spell/grammar diagnostics, the
//! native-vs-ONNX engine matrix, local model-pack lifecycle, and the speech lifecycle.
//!
//! The OS engines (NSSpellChecker, WinRT/SAPI, Web Speech) and the ONNX runtimes are thin
//! shells in the app crate; everything here is zero-I/O so the rule engine below works on
//! every platform at 0 MB, and the editor can render/apply diagnostics without knowing
//! which engine produced them.

use serde::{Deserialize, Serialize};

use crate::document::{BlockKind, DocPos, Document};

/// What a diagnostic is complaining about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticKind {
    Spell,
    Grammar,
}

impl DiagnosticKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Spell => "Spelling",
            Self::Grammar => "Grammar",
        }
    }
}

/// Which engine family produced a diagnostic or speaks/listens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    /// The pure rule engine in this module (common misspellings and small grammar rules).
    #[default]
    Rules,
    /// The operating system's own checker/voices/recognizer (0 MB bundled).
    Native,
    /// A downloadable local ONNX pack in the vault's `models/` area.
    Onnx,
}

impl EngineKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rules => "Built-in rules",
            Self::Native => "System",
            Self::Onnx => "Local model",
        }
    }
}

/// One finding over one text unit, in the same coordinates as find matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDiagnostic {
    pub start: DocPos,
    pub end: DocPos,
    pub kind: DiagnosticKind,
    pub message: String,
    pub suggestions: Vec<String>,
    pub engine: EngineKind,
}

impl TextDiagnostic {
    /// The flagged text (clamped to the unit, so a stale diagnostic reads empty, never panics).
    pub fn flagged_text(&self, doc: &Document) -> String {
        let Some(block) = doc.blocks.get(self.start.block_idx) else {
            return String::new();
        };
        let text = block.cell_text(self.start.cell_idx);
        let start = self.start.offset.min(text.len());
        let end = self.end.offset.min(text.len()).max(start);
        text.get(start..end).unwrap_or_default().to_string()
    }

    pub fn first_suggestion(&self) -> Option<&str> {
        self.suggestions.first().map(String::as_str)
    }
}

/// Replaces a diagnostic's range with its first suggestion (the way find-replace replaces a
/// match) and returns the caret just after the inserted text.
pub fn apply_diagnostic(doc: &mut Document, diagnostic: &TextDiagnostic) -> Option<DocPos> {
    let replacement = diagnostic.first_suggestion()?;
    let block = doc.blocks.get(diagnostic.start.block_idx)?;
    let id = block.id;
    let range = diagnostic.start.offset..diagnostic.end.offset;
    let caret = match block.kind {
        BlockKind::Table(_) => doc.replace_table_cell_range(id, diagnostic.start.cell_idx, range, replacement),
        _ => doc.replace_range(id, range, replacement),
    };
    Some(DocPos::cell(diagnostic.start.block_idx, diagnostic.start.cell_idx, caret.ok()?))
}

/// The narrow protocols the app's shells implement. `GrammarEngine` is pure (the rule
/// engine here is one implementation); TTS/STT are shell operations the app performs.
pub trait GrammarEngine {
    fn kind(&self) -> EngineKind;
    fn check_document(&self, doc: &Document) -> Vec<TextDiagnostic>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LanguageError {
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("failed: {0}")]
    Failed(String),
}

pub trait TtsEngine {
    fn kind(&self) -> EngineKind;
    fn speak(&mut self, text: &str) -> Result<(), LanguageError>;
    fn stop(&mut self);
    fn is_speaking(&self) -> bool;
}

pub trait SttEngine {
    fn kind(&self) -> EngineKind;
    fn start_listening(&mut self) -> Result<(), LanguageError>;
    fn stop(&mut self);
    fn is_listening(&self) -> bool;
    /// A finished transcript waiting to be inserted, when the recognizer
    /// produces text asynchronously (web/native callback engines). Engines
    /// that transcribe on stop return `None` here and hand text back directly.
    fn take_transcript(&mut self) -> Option<String> {
        None
    }
}

// ---------------------------------------------------------------------------
// Native-vs-ONNX matrix. One row per (platform, capability) the OS covers at
// 0 MB; anything missing from the table routes to a model pack or the rules.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
    Web,
    Other,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_family = "wasm") {
            Self::Web
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Other
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MacOs => "macOS",
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Web => "Web",
            Self::Other => "This platform",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Grammar,
    TextToSpeech,
    SpeechToText,
}

impl Capability {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Grammar => "Spell & grammar",
            Self::TextToSpeech => "Read aloud",
            Self::SpeechToText => "Dictation",
        }
    }
}

/// One native-OS row of the matrix: the OS engine's name, 0 MB bundled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeSupport {
    pub platform: Platform,
    pub capability: Capability,
    pub engine: &'static str,
}

/// Every (platform, capability) with a native OS engine. Add a row here to extend the
/// matrix; `native_support` is the only reader. Linux has no grammar/dictation row and
/// the web has no canvas spellcheck, so those route to packs/the rules.
pub const NATIVE_SUPPORT: &[NativeSupport] = &[
    NativeSupport { platform: Platform::MacOs, capability: Capability::Grammar, engine: "NSSpellChecker" },
    NativeSupport { platform: Platform::MacOs, capability: Capability::TextToSpeech, engine: "AVSpeechSynthesizer" },
    NativeSupport { platform: Platform::MacOs, capability: Capability::SpeechToText, engine: "SFSpeechRecognizer" },
    NativeSupport { platform: Platform::Windows, capability: Capability::Grammar, engine: "ISpellChecker" },
    NativeSupport { platform: Platform::Windows, capability: Capability::TextToSpeech, engine: "Windows.Media.SpeechSynthesis" },
    NativeSupport { platform: Platform::Windows, capability: Capability::SpeechToText, engine: "Windows.Media.SpeechRecognition" },
    NativeSupport { platform: Platform::Linux, capability: Capability::TextToSpeech, engine: "speech-dispatcher" },
    NativeSupport { platform: Platform::Web, capability: Capability::TextToSpeech, engine: "Web Speech API" },
    NativeSupport { platform: Platform::Web, capability: Capability::SpeechToText, engine: "Web Speech API" },
];

pub fn native_support(platform: Platform, capability: Capability) -> Option<&'static NativeSupport> {
    NATIVE_SUPPORT.iter().find(|row| row.platform == platform && row.capability == capability)
}

// ---------------------------------------------------------------------------
// Downloadable ONNX packs (the app shell downloads them into the vault).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelPackId {
    Grammar,
    Voice,
    Dictation,
}

impl ModelPackId {
    pub const ALL: [Self; 3] = [Self::Grammar, Self::Voice, Self::Dictation];

    pub const fn capability(self) -> Capability {
        match self {
            Self::Grammar => Capability::Grammar,
            Self::Voice => Capability::TextToSpeech,
            Self::Dictation => Capability::SpeechToText,
        }
    }

    /// The pack's directory name under the vault's `models/` area.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Grammar => "grammar",
            Self::Voice => "voice",
            Self::Dictation => "dictation",
        }
    }
}

/// One file a pack installs, as data: where it lives on the hub, where it lands in the
/// vault (the same relative path under `models/<pack>/`), and its exact size and SHA-256
/// (the hub's LFS hash) so a download is verified, never trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackFile {
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelPackSpec {
    pub id: ModelPackId,
    pub label: &'static str,
    /// The model family the pack installs (the runtime session is lazy-loaded by the shell).
    pub engine: &'static str,
    /// The Hugging Face repository the app-side fetcher downloads the pack from.
    pub repo: &'static str,
    pub size_mb: u32,
    /// On web-sized builds a smaller variant ships instead, when one exists.
    pub web_size_mb: Option<u32>,
    /// Every file the pack installs, in install order; the first is the weights file.
    pub files: &'static [PackFile],
}

impl ModelPackSpec {
    /// Total download size in bytes (the sum of the catalogue rows).
    pub fn total_bytes(self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    /// The weights file a pack installs first (`models/<pack>/<path>` in the vault).
    pub fn file_name(self) -> &'static str {
        self.files.first().map_or("", |file| file.path)
    }
}

const GRAMMAR_FILES: &[PackFile] = &[
    PackFile { path: "gec-tagger.int8.onnx", size: 128_754_455, sha256: "f792726053ded2024ad2a0450548ec2943abfd9e304862b1b3baede6242306db" },
    PackFile { path: "labels.json", size: 142_514, sha256: "6ac3bde2bef53180187c756f937fe9c8c9c71d03569c92b23f4ca6e5a2482cee" },
    PackFile { path: "merges.txt", size: 456_318, sha256: "1ce1664773c50f3e0cc8842619a93edc4624525b728b188a9e0be33b7726adc5" },
    PackFile { path: "vocab.json", size: 898_823, sha256: "9e7f63c2d15d666b52e21d250d2e513b87c9b713cfa6987a82ed89e5e6e50655" },
];

const VOICE_FILES: &[PackFile] = &[
    PackFile { path: "onnx/model_int8.onnx", size: 771_209, sha256: "58b6cdf0b79a10ad426d960258ef8017083f2eaa0a430985bdf0297070566d66" },
    PackFile { path: "onnx/model_int8.onnx_data", size: 38_322_176, sha256: "35582f56a6e78e49e03bd21f5adc5581a0ea9b111caf5f691ae3e5d3618cf91b" },
    PackFile { path: "onnx/mimi_decoder_int8.onnx", size: 90_402, sha256: "3594e7fce7b57d561b7e81816e2eb2b7fe7b3561cafcf58678f713065d1981b6" },
    PackFile { path: "onnx/mimi_decoder_int8.onnx_data", size: 24_796_112, sha256: "89a98f731f14acf6d17874dfdf706f90cfa5d44279e7249986aeb643147831e5" },
    PackFile { path: "tokenizer.json", size: 169_734, sha256: "bb2fb782d5a88704e224b6cb23663b44e60a29dc7c15fde71a2991a3efd0bdf0" },
    PackFile { path: "voices/default.bin", size: 256_000, sha256: "d9291d795d2b3b3ca5aaf0d61c44b378918c840824e7c0bc41cfb63e5b0c560b" },
];

const DICTATION_FILES: &[PackFile] = &[
    PackFile { path: "onnx/encoder_model_quantized.onnx", size: 74_923_158, sha256: "69c786908794eb9e2e50d7137c4e755abdde7b4bdebffd68fe0c292eee5ffc55" },
    PackFile { path: "onnx/decoder_model_merged_quantized.onnx", size: 90_830_447, sha256: "3bd2e7a7e94c608b1988fa035be1f1b1f2acdbe059f7fe5cc70d85201c2835f5" },
    PackFile { path: "tokenizer.json", size: 3_761_754, sha256: "7b913404bdd039af4756783218af4440bc07fb7d6d8258d677e34f95b3ec416f" },
];

/// The pack catalogue, as data. Sizes and hashes are the published hub files, not
/// downloads everyword bundles (the installer ships none of them).
pub const MODEL_PACKS: [ModelPackSpec; 3] = [
    ModelPackSpec { id: ModelPackId::Grammar, label: "Grammar pack", engine: "GECToR (grammar-en-cc)", repo: "kotoshu/grammar-en-cc", size_mb: 125, web_size_mb: Some(125), files: GRAMMAR_FILES },
    ModelPackSpec { id: ModelPackId::Voice, label: "Neural voice pack", engine: "Phonon 31M", repo: "onnx-community/phonon-31m-en-ONNX", size_mb: 62, web_size_mb: Some(62), files: VOICE_FILES },
    ModelPackSpec { id: ModelPackId::Dictation, label: "Offline dictation pack", engine: "Moonshine streaming", repo: "Workmind/moonshine-streaming-small-ONNX", size_mb: 160, web_size_mb: Some(50), files: DICTATION_FILES },
];

pub fn model_pack_spec(id: ModelPackId) -> &'static ModelPackSpec {
    MODEL_PACKS.iter().find(|spec| spec.id == id).unwrap_or(&MODEL_PACKS[0])
}

/// One pack's lifecycle: a single enum, transitions only through
/// [`transition_model_pack`]. `Ready` means the weights file is in the vault;
/// the runtime session still loads lazily, on first use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ModelPackState {
    #[default]
    NotInstalled,
    Downloading { pct: u8 },
    Ready,
    Failed { reason: String },
    Unavailable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPackEvent {
    DownloadStarted,
    Progress(u8),
    DownloadSucceeded,
    DownloadFailed { reason: String },
    Removed,
    MarkedUnavailable { reason: String },
}

/// Every `(ModelPackState, ModelPackEvent)` transition; events that make no sense in the
/// current state are no-ops (a second click while downloading restarts nothing).
pub fn transition_model_pack(state: ModelPackState, event: ModelPackEvent) -> ModelPackState {
    use ModelPackEvent as E;
    use ModelPackState as S;
    match (state, event) {
        (S::Downloading { .. }, E::DownloadStarted) => S::Downloading { pct: 0 },
        (S::NotInstalled | S::Failed { .. } | S::Ready, E::DownloadStarted) => S::Downloading { pct: 0 },
        (S::Unavailable { .. }, E::DownloadStarted) => S::Downloading { pct: 0 },
        (S::Downloading { .. }, E::Progress(pct)) => S::Downloading { pct: pct.min(100) },
        (other, E::Progress(_)) => other,
        (S::Downloading { .. }, E::DownloadSucceeded) => S::Ready,
        (other, E::DownloadSucceeded) => other,
        (S::Downloading { .. }, E::DownloadFailed { reason }) => S::Failed { reason },
        (other, E::DownloadFailed { .. }) => other,
        (_, E::Removed) => S::NotInstalled,
        (_, E::MarkedUnavailable { reason }) => S::Unavailable { reason },
    }
}

// ---------------------------------------------------------------------------
// The GECToR label engine: one word plus one edit label becomes the corrected
// word, as pure data rules. The app shell supplies (word range, label) pairs
// from the ONNX tagger; this decides what each label means, so the tagging
// session and the correction stay separately testable.
// ---------------------------------------------------------------------------

/// One token correction over a text unit, in byte ranges of that unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GecEdit {
    pub range: std::ops::Range<usize>,
    pub replacement: String,
}

/// The `-ing` spelling rules, as data: a verb ending and the rewrite it takes.
/// Checked in order against the lowercased word; the first row that matches wins.
const VERB_ING_RULES: &[(&str, &str)] = &[
    ("ie", "ying"),      // die -> dying
    ("ee", "eeing"),     // agree -> agreeing
    ("ye", "yeing"),     // dye -> dyeing
    ("oe", "oeing"),     // shoe -> shoeing
];

/// The verb's `-ing` form, preserving a leading capital (`Go` -> `Going`).
fn verb_ing(word: &str) -> String {
    let lower = word.to_lowercase();
    let capitalize = word.chars().next().is_some_and(|c| c.is_uppercase());
    let mut out = if let Some((ending, replacement)) = VERB_ING_RULES.iter().find(|(ending, _)| lower.ends_with(ending)) {
        format!("{}{}", &lower[..lower.len() - ending.len()], replacement)
    } else if lower.ends_with('e') {
        format!("{}ing", &lower[..lower.len() - 1])
    } else if lower.ends_with('c') && lower.chars().nth(lower.len().saturating_sub(2)).is_some_and(|c| "aeiou".contains(c)) {
        format!("{lower}king")
    } else if doubles_final_consonant(&lower) {
        format!("{}{}ing", lower, lower.chars().last().unwrap_or_default())
    } else {
        format!("{lower}ing")
    };
    if capitalize {
        let mut chars = out.chars();
        out = match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => out,
        };
    }
    out
}

/// `run`/`swim`/`stop` double the final consonant; `open`/`visit` (two vowel
/// sounds, no stress shift) and `want`/`help` (consonant clusters) do not.
fn doubles_final_consonant(lower: &str) -> bool {
    let chars: Vec<char> = lower.chars().collect();
    let vowel_groups = chars.iter().filter(|c| "aeiou".contains(**c)).fold(0usize, |count, c| {
        count + usize::from("aeiou".contains(*c))
    });
    let is_vowel_run = |c: char| "aeiou".contains(c);
    chars.len() >= 3
        && vowel_groups == 1
        && !is_vowel_run(chars[chars.len() - 1])
        && !"wxy".contains(chars[chars.len() - 1])
        && is_vowel_run(chars[chars.len() - 2])
        && !is_vowel_run(chars[chars.len() - 3])
}

/// What one GECToR label does to one word. `None` means the label carries no
/// correction this engine can state (`$MERGE_*` joins with the next token, which
/// a per-word diagnostic cannot express), so the word stays as typed.
pub fn apply_gec_label(word: &str, label: &str) -> Option<String> {
    if let Some(replacement) = label.strip_prefix("$REPLACE_") {
        Some(replacement.to_string())
    } else if let Some(appended) = label.strip_prefix("$APPEND_") {
        Some(if word.is_empty() { appended.to_string() } else { format!("{word} {appended}") })
    } else {
        match label {
            "$KEEP" => Some(word.to_string()),
            "$DELETE" => Some(String::new()),
            "$TRANSFORM_CASE_LOWER" => Some(word.to_lowercase()),
            "$TRANSFORM_CASE_UPPER" => Some(word.to_uppercase()),
            "$TRANSFORM_CASE_CAPITALIZE" => {
                let mut chars = word.chars();
                Some(match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => word.to_string(),
                })
            }
            "$TRANSFORM_VERB_ING" => Some(verb_ing(word)),
            _ => None,
        }
    }
}

/// Applies non-overlapping edits to `text` right-to-left and returns the corrected
/// text with the edits that landed (sorted by range). Edits outside the text, off a
/// char boundary, or overlapping an earlier one are dropped, never panicked on: a
/// stale model pass must not corrupt the document.
pub fn apply_gec_edits(text: &str, edits: Vec<GecEdit>) -> (String, Vec<GecEdit>) {
    let mut kept: Vec<GecEdit> = Vec::new();
    let mut sorted = edits;
    sorted.sort_by_key(|edit| edit.range.start);
    let mut next_free = 0usize;
    for edit in sorted {
        let valid = edit.range.start >= next_free
            && edit.range.end <= text.len()
            && edit.range.start <= edit.range.end
            && text.is_char_boundary(edit.range.start)
            && text.is_char_boundary(edit.range.end)
            && text[edit.range.clone()] != edit.replacement;
        if valid {
            next_free = edit.range.end;
            kept.push(edit);
        }
    }
    let mut corrected = text.to_string();
    for edit in kept.iter().rev() {
        corrected.replace_range(edit.range.clone(), &edit.replacement);
    }
    (corrected, kept)
}

/// Sentence ranges in one text unit (byte ranges, spaces trimmed): a sentence ends
/// after `.`/`!`/`?` plus whitespace, or at a newline — except a dot that ends an
/// abbreviation or an initial. The grammar tagger and the voice pack both work a
/// sentence at a time; the rule engine does not need this.
pub fn split_sentences(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (byte, ch) in text.char_indices() {
        if start.is_none() && !ch.is_whitespace() {
            start = Some(byte);
        }
        // A dot ending an abbreviation (`Mr.`, `e.g.`, an initial `J.`) is not a terminator:
        // splitting there would feed the tagger/voice the fragment `Mr.` as a sentence.
        let abbrev_dot = ch == '.' && {
            let before = &text[..byte];
            let word_start = before.rfind(|c: char| !c.is_alphabetic());
            let word = word_start.map_or(before, |s| &before[s + before[s..].chars().next().map_or(0, char::len_utf8)..]);
            let lower = before.to_lowercase();
            ABBREVIATIONS.contains(&word.to_lowercase().as_str())
                || lower.ends_with("e.g") || lower.ends_with("i.e")
                || (word.chars().count() == 1 && word.chars().next().is_some_and(char::is_uppercase))
        };
        let sentence_end = (".!?".contains(ch) && !abbrev_dot && text[byte + ch.len_utf8()..].starts_with(|c: char| c.is_whitespace() || c == '\0'))
            || ch == '\n';
        if sentence_end && let Some(s) = start.take() {
            let end = if ch == '\n' { byte } else { byte + ch.len_utf8() };
            if s < end {
                out.push(s..end);
            }
        }
    }
    if let Some(s) = start {
        let end = text.trim_end().len();
        if s < end {
            out.push(s..end);
        }
    }
    out.into_iter().filter(|range| !text[range.clone()].trim().is_empty()).collect()
}

// ---------------------------------------------------------------------------
// Speech lifecycle (read-aloud karaoke range + dictation partials).
// ---------------------------------------------------------------------------

/// The speech lifecycle: one enum for speaking/listening, never boolean soup.
/// `Speaking` carries the range being voiced so the canvas highlights the current words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SpeechState {
    #[default]
    Idle,
    Speaking { start: DocPos, end: DocPos },
    Listening { partial: String },
    Failed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechEvent {
    SpeakStarted { start: DocPos, end: DocPos },
    WordBoundary { start: DocPos, end: DocPos },
    ListenStarted,
    PartialHeard(String),
    HeardFinal,
    Stopped,
    Failed { reason: String },
}

/// Every `(SpeechState, SpeechEvent)` transition. Word boundaries only move the
/// highlight while speaking; a stop always lands back in `Idle`.
pub fn transition_speech(state: SpeechState, event: SpeechEvent) -> SpeechState {
    use SpeechEvent as E;
    use SpeechState as S;
    match (state, event) {
        (_, E::SpeakStarted { start, end }) => S::Speaking { start, end },
        (S::Speaking { .. }, E::WordBoundary { start, end }) => S::Speaking { start, end },
        (other, E::WordBoundary { .. }) => other,
        (_, E::ListenStarted) => S::Listening { partial: String::new() },
        (S::Listening { .. }, E::PartialHeard(text)) => S::Listening { partial: text },
        (other, E::PartialHeard(_)) => other,
        (S::Listening { .. }, E::HeardFinal) => S::Idle,
        (other, E::HeardFinal) => other,
        (S::Speaking { .. } | S::Listening { .. } | S::Failed { .. }, E::Stopped) => S::Idle,
        (other, E::Stopped) => other,
        (_, E::Failed { reason }) => S::Failed { reason },
    }
}

// ---------------------------------------------------------------------------
// The built-in rule engine: 0 MB, every platform, deliberately conservative
// (unknown words are never flagged — only known misspellings and small,
// unambiguous grammar rules are, so names and jargon stay silent).
// ---------------------------------------------------------------------------

/// Common misspellings, as data: what was typed, what it almost certainly meant.
const MISSPELLINGS: &[(&str, &str)] = &[
    ("teh", "the"), ("recieve", "receive"), ("seperate", "separate"), ("adress", "address"),
    ("occured", "occurred"), ("accomodate", "accommodate"), ("enviroment", "environment"),
    ("goverment", "government"), ("independant", "independent"), ("knowlege", "knowledge"),
    ("libary", "library"), ("milion", "million"), ("neccessary", "necessary"),
    ("occassion", "occasion"), ("posession", "possession"), ("publically", "publicly"),
    ("realise", "realize"), ("refering", "referring"), ("rember", "remember"),
    ("rythm", "rhythm"), ("succesful", "successful"), ("tommorrow", "tomorrow"),
    ("truely", "truly"), ("untill", "until"), ("wierd", "weird"), ("withing", "within"),
    ("writen", "written"), ("youse", "use"), ("definately", "definitely"),
    ("goverments", "governments"), ("seige", "siege"), ("existance", "existence"),
];

/// Stems whose vowel letter takes the consonant article (`a university`, `a usual day`,
/// `a eulogy`): the `yoo` sound. Bare `uni` must NOT be a row — `uninvited`/`unimaginable`
/// start `uni` too but take `an`, so the rows are the specific `yoo`-onset stems.
const VOWEL_SOUND_EXCEPTIONS: &[&str] = &[
    "unif", "uniq", "unit", "unio", "univ", "uniso", "unix", "use", "user", "usual", "usur",
    "util", "utensil", "urin", "one", "once", "eu",
];

/// Silent-`h` stems that take the vowel article despite the consonant letter (`an hour`).
const SILENT_H_EXCEPTIONS: &[&str] = &["hour", "honest", "honor", "heir"];

const ABBREVIATIONS: &[&str] = &["e", "i", "etc", "vs", "mr", "mrs", "ms", "dr", "st", "approx"];

struct WordToken {
    start: usize,
    end: usize,
    lower: String,
}

/// Alphabetic tokens (apostrophes inside a word stay inside), with byte ranges.
fn word_tokens(text: &str) -> Vec<WordToken> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    let mut prev_end = 0usize;
    let mut last_was_letter = false;
    for (byte, ch) in text.char_indices() {
        let is_letter = ch.is_alphabetic();
        let joins = ch == '\'' && last_was_letter && start.is_some();
        if is_letter || joins {
            if start.is_none() {
                start = Some(byte);
            }
        } else if let Some(s) = start.take() {
            tokens.push(WordToken { start: s, end: prev_end, lower: text[s..prev_end].to_lowercase() });
        }
        last_was_letter = is_letter;
        prev_end = byte + ch.len_utf8();
    }
    if let Some(s) = start {
        tokens.push(WordToken { start: s, end: prev_end, lower: text[s..prev_end].to_lowercase() });
    }
    tokens
}

/// The suggestion in the flagged word's casing (`Teh` → `The`, `TEH` → `THE`).
fn in_case_of(word: &str, suggestion: &str) -> String {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        suggestion.to_uppercase()
    } else if word.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars = suggestion.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    } else {
        suggestion.to_string()
    }
}

fn takes_an(next_lower: &str) -> Option<bool> {
    if SILENT_H_EXCEPTIONS.iter().any(|p| next_lower.starts_with(p)) {
        return Some(true);
    }
    if VOWEL_SOUND_EXCEPTIONS.iter().any(|p| next_lower.starts_with(p)) {
        return Some(false);
    }
    match next_lower.chars().next() {
        Some(c) if "aeiou".contains(c.to_ascii_lowercase()) => Some(true),
        Some(c) if c.is_alphabetic() => Some(false),
        _ => None,
    }
}

/// The zero-dependency checker the app runs when no native/ONNX engine is chosen:
/// known misspellings, repeated words, `a`/`an`, and sentence-initial capitals.
#[derive(Debug, Clone, Default)]
pub struct RuleGrammarEngine {
    user_words: Vec<String>,
}

impl RuleGrammarEngine {
    /// `user_words` are names the user taught the checker (stored lowercased here).
    pub fn new(user_words: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut words: Vec<String> = user_words
            .into_iter()
            .map(|w| w.into().trim().to_lowercase())
            .filter(|w| !w.is_empty())
            .collect();
        words.sort();
        words.dedup();
        Self { user_words: words }
    }

    fn known_word(&self, lower: &str) -> bool {
        self.user_words.binary_search_by(|w| w.as_str().cmp(lower)).is_ok()
    }
}

impl GrammarEngine for RuleGrammarEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Rules
    }

    fn check_document(&self, doc: &Document) -> Vec<TextDiagnostic> {
        let mut out = Vec::new();
        for (block_idx, block) in doc.blocks.iter().enumerate() {
            // Code, maths, images and contents lists are never prose-checked.
            match &block.kind {
                BlockKind::Code(_) | BlockKind::Math(_) | BlockKind::Image(_) | BlockKind::Divider | BlockKind::TableOfContents(_) => continue,
                _ => {}
            }
            let cells = match &block.kind {
                BlockKind::Table(table) => table.cell_count(),
                _ => 1,
            };
            // Headings may start lowercase fragments by design; sentence rules skip them.
            let style = block.style.as_str();
            let heading = style.starts_with("heading") || style == "title";
            for cell_idx in 0..cells {
                let text = block.cell_text(cell_idx);
                out.extend(self.check_unit(&text, block_idx, cell_idx, heading));
            }
        }
        out
    }
}

impl RuleGrammarEngine {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &self,
        out: &mut Vec<TextDiagnostic>,
        block_idx: usize,
        cell_idx: usize,
        range: std::ops::Range<usize>,
        kind: DiagnosticKind,
        message: &str,
        suggestions: Vec<String>,
    ) {
        out.push(TextDiagnostic {
            start: DocPos::cell(block_idx, cell_idx, range.start),
            end: DocPos::cell(block_idx, cell_idx, range.end),
            kind,
            message: message.to_string(),
            suggestions,
            engine: EngineKind::Rules,
        });
    }

    fn check_unit(&self, text: &str, block_idx: usize, cell_idx: usize, heading: bool) -> Vec<TextDiagnostic> {
        let mut out = Vec::new();
        let tokens = word_tokens(text);

        for (i, token) in tokens.iter().enumerate() {
            let word = &text[token.start..token.end];

            if !self.known_word(&token.lower)
                && let Some(&(_, fix)) = MISSPELLINGS.iter().find(|&&(bad, _)| bad == token.lower)
            {
                self.push(&mut out, block_idx, cell_idx, token.start..token.end, DiagnosticKind::Spell,
                    "Possible spelling mistake", vec![in_case_of(word, fix)]);
            }

            // Repeated word: the same word twice with nothing but spaces between.
            if let Some(next) = tokens.get(i + 1)
                && next.lower == token.lower
                && text[token.end..next.start].trim().is_empty()
                && !token.lower.is_empty()
            {
                self.push(&mut out, block_idx, cell_idx, token.start..next.end, DiagnosticKind::Grammar,
                    "Repeated word", vec![word.to_string()]);
            }

            // a/an before the following word.
            let article = token.lower.as_str();
            if (article == "a" || article == "an")
                && let Some(next) = tokens.get(i + 1)
                && text[token.end..next.start].trim().is_empty()
                && let Some(want_an) = takes_an(&next.lower)
                && want_an != (article == "an")
            {
                let fix = if want_an { "an" } else { "a" };
                self.push(&mut out, block_idx, cell_idx, token.start..token.end, DiagnosticKind::Grammar,
                    if want_an { "Use “an” here" } else { "Use “a” here" }, vec![in_case_of(word, fix)]);
            }
        }

        // Sentence-initial capitals: after unit/line start or [.!?] + space, a lowercase
        // letter that is not part of an abbreviation (`e.g. this`) is flagged.
        if !heading {
            let bytes: Vec<(usize, char)> = text.char_indices().collect();
            for (i, &(byte, ch)) in bytes.iter().enumerate() {
                if !ch.is_lowercase() || !ch.is_alphabetic() {
                    continue;
                }
                // Walk back over the whole whitespace run (and any closing quotes/brackets
                // hugging the terminator): `done.  next`, `done.\tnext` and `"Done." next`
                // all start a sentence, not just the single-space shape.
                let mut j = i;
                let mut saw_newline = false;
                while j > 0 {
                    let p = bytes[j - 1].1;
                    if p == '\n' {
                        saw_newline = true;
                        break;
                    }
                    if p.is_whitespace() || "\"'”’)]}".contains(p) {
                        j -= 1;
                    } else {
                        break;
                    }
                }
                let terminator = (j > 0).then(|| bytes[j - 1].1);
                let sentence_start = saw_newline || j == 0 || terminator.is_some_and(|p| ".!?".contains(p));
                if !sentence_start {
                    continue;
                }
                // `e.g. word`/`i.e. word`: the text before the dot ends an abbreviation.
                let before = text[..byte].trim_end().to_lowercase();
                if before.ends_with("e.g.") || before.ends_with("i.e.") {
                    continue;
                }
                if terminator == Some('.')
                    && let Some(&(dot_byte, _)) = bytes.get(j - 1)
                {
                    let word_start = text[..dot_byte].rfind(|c: char| !c.is_alphabetic());
                    // Advance past the separator by its real length: `“mr.` has a 3-byte
                    // separator, and `s + 1` slices mid-character (panic).
                    let prev_word = word_start.map_or(&text[..dot_byte], |s| {
                        &text[s + text[s..].chars().next().map_or(0, char::len_utf8)..dot_byte]
                    });
                    if ABBREVIATIONS.contains(&prev_word.to_lowercase().as_str()) {
                        continue;
                    }
                }
                let end = byte + ch.len_utf8();
                self.push(&mut out, block_idx, cell_idx, byte..end, DiagnosticKind::Grammar,
                    "Capitalize the first letter", vec![ch.to_uppercase().collect()]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StyleSet;

    fn engine() -> RuleGrammarEngine {
        RuleGrammarEngine::new(["xuckl"])
    }

    fn doc_with(text: &str) -> Document {
        let mut d = Document::new("d", "T", StyleSet::default_presets());
        let _ = d.push_paragraph("body", text);
        d
    }

    fn flagged(d: &Document) -> Vec<(DiagnosticKind, String, Vec<String>)> {
        engine()
            .check_document(d)
            .iter()
            .map(|x| (x.kind, x.flagged_text(d), x.suggestions.clone()))
            .collect()
    }

    #[test]
    fn rule_engine_cases() {
        // (name, text, expected [(kind, flagged, first suggestion)])
        type RuleCase = (&'static str, &'static str, Vec<(DiagnosticKind, &'static str, &'static str)>);
        let cases: Vec<RuleCase> = vec![
            ("misspelling", "Teh cat sat.", vec![(DiagnosticKind::Spell, "Teh", "The")]),
            ("uppercase misspelling keeps case", "TEH CAT", vec![(DiagnosticKind::Spell, "TEH", "THE")]),
            ("user word is silent", "I saw xuckl today.", vec![]),
            ("unknown name is silent", "Zorblax arrived.", vec![]),
            ("repeated word", "The the cat sat.", vec![(DiagnosticKind::Grammar, "The the", "The")]),
            ("a before vowel", "A apple fell.", vec![(DiagnosticKind::Grammar, "A", "An")]),
            ("an before consonant", "An dog ran.", vec![(DiagnosticKind::Grammar, "An", "A")]),
            ("a university is correct", "A university degree", vec![]),
            ("an hour-ish vowel is fine", "An apple a day", vec![]),
            ("a uninvited guest takes an", "A uninvited guest arrived.", vec![(DiagnosticKind::Grammar, "A", "An")]),
            ("an unimaginable feat is correct", "An unimaginable feat.", vec![]),
            ("a eulogy is correct", "A eulogy was given.", vec![]),
            ("a european trip is correct", "A European trip.", vec![]),
            ("a usual day is correct", "A usual day.", vec![]),
            ("a utility bill is correct", "A utility bill.", vec![]),
            ("an hour is correct", "An hour passed.", vec![]),
            ("a honest mistake takes an", "A honest mistake.", vec![(DiagnosticKind::Grammar, "A", "An")]),
            ("sentence capital", "done. now go.", vec![(DiagnosticKind::Grammar, "d", "D"), (DiagnosticKind::Grammar, "n", "N")]),
            ("sentence capital after two spaces", "done.  now go.", vec![(DiagnosticKind::Grammar, "d", "D"), (DiagnosticKind::Grammar, "n", "N")]),
            ("sentence capital after a tab", "done.\tnow go.", vec![(DiagnosticKind::Grammar, "d", "D"), (DiagnosticKind::Grammar, "n", "N")]),
            ("sentence capital after a closing quote", "\"Done.\" now go.", vec![(DiagnosticKind::Grammar, "n", "N")]),
            ("abbreviation is not a sentence", "Use e.g. this one.", vec![]),
            ("curly quote before abbreviation", "“mr. smith went.", vec![]),
            ("clean prose", "The cat sat. A dog ran.", vec![]),
            ("empty unit", "", vec![]),
        ];
        for (name, text, expected) in cases {
            let d = doc_with(text);
            let flags = flagged(&d);
            let got: Vec<_> = flags
                .iter()
                .map(|(k, f, s)| (*k, f.as_str(), s.first().map(String::as_str).unwrap_or_default()))
                .collect();
            assert_eq!(got, expected, "case: {name}");
        }
    }

    #[test]
    fn rule_engine_skips_code_tables_are_checked_by_cell() {
        let mut d = Document::new("d", "T", StyleSet::default_presets());
        let _ = d.push_code_block("rust", "let teh = 1;", false);
        let head = d.blocks.len();
        let _ = d.push_paragraph("heading-1", "teh heading starts low");
        let t = d.insert_table_after(d.blocks.len() - 1, 1, 1, false);
        let _ = d.replace_table_cell_range(t, 0, 0..0, "teh cell");
        let diags = engine().check_document(&d);
        assert!(diags.iter().all(|x| x.start.block_idx != 0), "code is never prose-checked");
        // The heading still gets spelling (just no sentence-capital rule).
        assert!(diags.iter().any(|x| x.kind == DiagnosticKind::Spell && x.start.block_idx == head));
        let cell = diags.iter().find(|x| x.start.block_idx == d.blocks.len() - 1);
        assert_eq!(cell.map(|x| (x.start.cell_idx, x.flagged_text(&d))), Some((0, "teh".to_string())));
    }

    #[test]
    fn applying_a_diagnostic_replaces_its_range() {
        let mut d = doc_with("Teh cat sat teh.");
        let first = engine().check_document(&d)[0].clone();
        let caret = apply_diagnostic(&mut d, &first);
        assert_eq!(d.blocks[0].plain_text(), "The cat sat teh.");
        assert_eq!(caret, Some(DocPos::at(0, 3)));
    }

    #[test]
    fn model_pack_transition_table() {
        use ModelPackEvent as E;
        use ModelPackState as S;
        let cases = [
            ("install starts at zero", S::NotInstalled, E::DownloadStarted, S::Downloading { pct: 0 }),
            ("progress clamps", S::Downloading { pct: 10 }, E::Progress(140), S::Downloading { pct: 100 }),
            ("progress ignored when idle", S::NotInstalled, E::Progress(50), S::NotInstalled),
            ("success lands ready", S::Downloading { pct: 90 }, E::DownloadSucceeded, S::Ready),
            ("stray success ignored", S::NotInstalled, E::DownloadSucceeded, S::NotInstalled),
            ("failure keeps reason", S::Downloading { pct: 1 }, E::DownloadFailed { reason: "offline".into() }, S::Failed { reason: "offline".into() }),
            ("retry from failed", S::Failed { reason: "offline".into() }, E::DownloadStarted, S::Downloading { pct: 0 }),
            ("remove from ready", S::Ready, E::Removed, S::NotInstalled),
            ("remove while downloading cancels", S::Downloading { pct: 5 }, E::Removed, S::NotInstalled),
            ("unavailable sticks until retry", S::NotInstalled, E::MarkedUnavailable { reason: "web".into() }, S::Unavailable { reason: "web".into() }),
            ("re-click while downloading does not restart", S::Downloading { pct: 42 }, E::DownloadStarted, S::Downloading { pct: 0 }),
        ];
        for (name, start, event, expected) in cases {
            assert_eq!(transition_model_pack(start, event), expected, "case: {name}");
        }
    }

    #[test]
    fn speech_transition_table() {
        use SpeechEvent as E;
        use SpeechState as S;
        let a = DocPos::at(0, 0);
        let b = DocPos::at(0, 3);
        let cases = [
            ("speak from idle", S::Idle, E::SpeakStarted { start: a, end: b }, S::Speaking { start: a, end: b }),
            ("word boundary moves highlight", S::Speaking { start: a, end: b }, E::WordBoundary { start: b, end: DocPos::at(0, 7) }, S::Speaking { start: b, end: DocPos::at(0, 7) }),
            ("word boundary ignored when idle", S::Idle, E::WordBoundary { start: a, end: b }, S::Idle),
            ("stop while speaking idles", S::Speaking { start: a, end: b }, E::Stopped, S::Idle),
            ("listen starts empty", S::Idle, E::ListenStarted, S::Listening { partial: String::new() }),
            ("partial replaces partial", S::Listening { partial: "hel".into() }, E::PartialHeard("hello".into()), S::Listening { partial: "hello".into() }),
            ("final heard idles", S::Listening { partial: "hello".into() }, E::HeardFinal, S::Idle),
            ("stop while listening idles", S::Listening { partial: "x".into() }, E::Stopped, S::Idle),
            ("failure is a state", S::Speaking { start: a, end: b }, E::Failed { reason: "no voice".into() }, S::Failed { reason: "no voice".into() }),
            ("stop after failure idles", S::Failed { reason: "no voice".into() }, E::Stopped, S::Idle),
            ("double stop is a no-op", S::Idle, E::Stopped, S::Idle),
        ];
        for (name, start, event, expected) in cases {
            assert_eq!(transition_speech(start, event), expected, "case: {name}");
        }
    }

    #[test]
    fn native_matrix_and_pack_catalogue_are_data() {
        let cases = [
            ("macos grammar is native", native_support(Platform::MacOs, Capability::Grammar).map(|r| r.engine), Some("NSSpellChecker")),
            ("windows tts is native", native_support(Platform::Windows, Capability::TextToSpeech).map(|r| r.engine), Some("Windows.Media.SpeechSynthesis")),
            ("linux grammar has no native row", native_support(Platform::Linux, Capability::Grammar).map(|r| r.engine), None),
            ("linux tts is speech-dispatcher", native_support(Platform::Linux, Capability::TextToSpeech).map(|r| r.engine), Some("speech-dispatcher")),
            ("web grammar has no native row", native_support(Platform::Web, Capability::Grammar).map(|r| r.engine), None),
            ("web dictation is native", native_support(Platform::Web, Capability::SpeechToText).map(|r| r.engine), Some("Web Speech API")),
        ];
        for (name, got, expected) in cases {
            assert_eq!(got, expected, "case: {name}");
        }
        assert_eq!(model_pack_spec(ModelPackId::Grammar).size_mb, 125);
        assert_eq!(model_pack_spec(ModelPackId::Voice).repo, "onnx-community/phonon-31m-en-ONNX");
        assert_eq!(model_pack_spec(ModelPackId::Voice).file_name(), "onnx/model_int8.onnx");
        assert_eq!(model_pack_spec(ModelPackId::Dictation).web_size_mb, Some(50));
        for pack in ModelPackId::ALL {
            let spec = model_pack_spec(pack);
            assert_eq!(pack.capability(), spec.id.capability(), "pack {:?} routes to its capability", pack);
            assert_eq!(spec.total_bytes(), spec.files.iter().map(|f| f.size).sum::<u64>(), "pack {:?} sizes add up", pack);
            assert!(!spec.files.is_empty(), "pack {:?} installs files", pack);
            for file in spec.files {
                assert_eq!(file.sha256.len(), 64, "pack {:?} file {} carries a sha256", pack, file.path);
            }
        }
    }

    #[test]
    fn gec_label_table() {
        let cases: Vec<(&str, &str, &str, Option<&str>)> = vec![
            ("keep", "has", "$KEEP", Some("has")),
            ("delete", "the", "$DELETE", Some("")),
            ("replace", "has", "$REPLACE_have", Some("have")),
            ("replace multiword", "go", "$REPLACE_went to", Some("went to")),
            ("append", "am", "$APPEND_to", Some("am to")),
            ("append to empty word", "", "$APPEND_to", Some("to")),
            ("capitalize", "hello", "$TRANSFORM_CASE_CAPITALIZE", Some("Hello")),
            ("lower", "Hello", "$TRANSFORM_CASE_LOWER", Some("hello")),
            ("upper", "hello", "$TRANSFORM_CASE_UPPER", Some("HELLO")),
            ("merge unsupported keeps word", "word", "$MERGE_the", None),
            ("unknown label keeps word", "word", "$FROBNICATE", None),
        ];
        for (name, word, label, expected) in cases {
            assert_eq!(apply_gec_label(word, label).as_deref(), expected, "case: {name}");
        }
    }

    #[test]
    fn verb_ing_table() {
        let cases = [
            ("make", "making"), ("dance", "dancing"), ("die", "dying"), ("lie", "lying"),
            ("run", "running"), ("swim", "swimming"), ("stop", "stopping"), ("open", "opening"),
            ("visit", "visiting"), ("want", "wanting"), ("go", "going"), ("agree", "agreeing"),
            ("panic", "panicking"), ("Go", "Going"), ("RUN", "Running"),
        ];
        for (word, expected) in cases {
            assert_eq!(apply_gec_label(word, "$TRANSFORM_VERB_ING").as_deref(), Some(expected), "case: {word}");
        }
    }

    #[test]
    fn gec_edits_apply_and_drop_stale_ones() {
        let text = "I has a apple.";
        let (corrected, kept) = apply_gec_edits(text, vec![
            GecEdit { range: 2..5, replacement: "have".to_string() },
            GecEdit { range: 6..7, replacement: "an".to_string() },
            GecEdit { range: 6..7, replacement: "the".to_string() },
            GecEdit { range: 90..95, replacement: "gone".to_string() },
            GecEdit { range: 2..5, replacement: "have".to_string() },
        ]);
        assert_eq!(corrected, "I have an apple.");
        assert_eq!(kept.len(), 2, "later overlapping and out-of-range edits are dropped");
        let (same, kept) = apply_gec_edits(text, vec![GecEdit { range: 2..5, replacement: "has".to_string() }]);
        assert_eq!(same, text);
        assert!(kept.is_empty(), "a no-op replacement is not an edit");
    }

    #[test]
    fn sentence_split_table() {
        let cases: Vec<(&str, Vec<&str>)> = vec![
            ("One sentence.", vec!["One sentence."]),
            ("First. Second one!", vec!["First.", "Second one!"]),
            ("  Leading space.  Trailing  ", vec!["Leading space.", "Trailing"]),
            ("No terminator", vec!["No terminator"]),
            ("", vec![]),
            ("   ", vec![]),
            ("Line one\nLine two here", vec!["Line one", "Line two here"]),
            ("Wait... really? Yes.", vec!["Wait...", "really?", "Yes."]),
            ("Mr. Smith went home. He slept.", vec!["Mr. Smith went home.", "He slept."]),
            ("Use e.g. this one. Done now.", vec!["Use e.g. this one.", "Done now."]),
            ("Dr. No is here! Really?", vec!["Dr. No is here!", "Really?"]),
            ("Initials stay together. J. R. R. Tolkien wrote.", vec!["Initials stay together.", "J. R. R. Tolkien wrote."]),
        ];
        for (name, (text, expected)) in cases.iter().enumerate() {
            let got: Vec<&str> = split_sentences(text).into_iter().map(|r| &text[r]).collect();
            assert_eq!(got, *expected, "case: {name} {text:?}");
        }
    }
}
