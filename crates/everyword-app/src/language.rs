//! The shell side of writing assistance: which engine runs per platform, and the
//! OS/ONNX adapters behind the core traits. The core stays pure; everything that
//! touches the operating system, a subprocess, or the vault lives here.
//!
//! Default routing is data (`default_backend` reads the core native-support matrix):
//! macOS/Windows get the OS checker, Linux/web get the 0 MB rule engine, and any
//! platform can switch to a downloaded ONNX pack from Settings ▸ Writing. The native
//! macOS/Windows checkers and the ONNX runtimes are not linked yet — those adapters
//! report no diagnostics instead of pretending, and their exact OS APIs are named on
//! each one so the FFI drop-in is mechanical.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use everyword_core::{
    Capability, DiagnosticKind, Document, EngineKind, GrammarEngine, LanguageError, ModelPackId,
    ModelPackState, Platform, RuleGrammarEngine, SttEngine, TextDiagnostic, TtsEngine, native_support,
};
use everyword_store::Vault;

/// Which grammar engine the editor runs. One value, never scattered booleans.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrammarBackend {
    /// The pure core rules (works everywhere, 0 MB).
    #[default]
    Rules,
    /// The OS spellchecker (macOS `NSSpellChecker`, Windows `ISpellChecker`).
    Native,
    /// The downloaded GECToR ONNX pack.
    Onnx,
}

impl GrammarBackend {
    pub const ALL: [Self; 3] = [Self::Rules, Self::Native, Self::Onnx];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rules => "Built-in rules",
            Self::Native => "System",
            Self::Onnx => "Local model",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Rules => 0,
            Self::Native => 1,
            Self::Onnx => 2,
        }
    }

    pub const fn from_index(ix: usize) -> Self {
        match ix {
            1 => Self::Native,
            2 => Self::Onnx,
            _ => Self::Rules,
        }
    }
}

/// The platform default, read off the core matrix: a native grammar row means the OS
/// checker, otherwise the rule engine (Linux/web) until a pack is installed.
pub fn default_backend(platform: Platform) -> GrammarBackend {
    if native_support(platform, Capability::Grammar).is_some() {
        GrammarBackend::Native
    } else {
        GrammarBackend::Rules
    }
}

/// The grammar engines behind one trait, so the editor's refresh path is one call
/// regardless of which backend is selected.
pub enum AppGrammarEngine {
    Rules(RuleGrammarEngine),
    /// macOS `NSSpellChecker` / Windows `ISpellChecker` FFI lands here; until it is
    /// linked this adapter honestly returns no diagnostics (the rule engine is the
    /// fallback the user can pick in the same menu).
    Native,
    /// Lazy `ort` session over the grammar pack; created on first check once the
    /// runtime is linked. `pack_ready` is the vault file's presence.
    Onnx { pack_ready: bool },
}

impl GrammarEngine for AppGrammarEngine {
    fn kind(&self) -> EngineKind {
        match self {
            Self::Rules(_) => EngineKind::Rules,
            Self::Native => EngineKind::Native,
            Self::Onnx { .. } => EngineKind::Onnx,
        }
    }

    fn check_document(&self, doc: &Document) -> Vec<TextDiagnostic> {
        match self {
            Self::Rules(engine) => engine.check_document(doc),
            Self::Native => native_check_document(doc),
            // No runtime linked yet: a ready pack alone cannot produce corrections.
            Self::Onnx { .. } => Vec::new(),
        }
    }
}

/// The native spellchecker adapters. macOS: `NSSpellChecker.sharedSpellChecker`
/// (`checkString:options:` + `guessesForWord:`); Windows: `ISpellChecker` via COM
/// (`SpellCheck`/`Suggest`); web has no canvas spellcheck. None are linked yet, so
/// this returns nothing rather than borrowing another engine's answers.
fn native_check_document(_doc: &Document) -> Vec<TextDiagnostic> {
    Vec::new()
}

/// Each pack's state from the vault: installed bytes on disk are `Ready`, a vault-less
/// (web) session can never hold packs, everything else is `NotInstalled`.
pub fn pack_states(vault: Option<&Vault>) -> [ModelPackState; 3] {
    ModelPackId::ALL.map(|pack| match vault {
        Some(vault) if vault.model_pack_ready(pack) => ModelPackState::Ready,
        Some(_) => ModelPackState::NotInstalled,
        None => ModelPackState::Unavailable { reason: "No local storage in this build".to_string() },
    })
}

/// Linux speech-dispatcher/espeak binaries, tried in order, as data the TTS shell reads.
#[cfg(target_os = "linux")]
const LINUX_TTS: &[(&str, &[&str])] = &[
    ("spd-say", &[]),
    ("espeak-ng", &[]),
    ("espeak", &[]),
    ("flite", &["-t"]),
];

/// The OS text-to-speech adapter. Linux speaks through speech-dispatcher/espeak when
/// the user has them installed (0 MB bundled); macOS would be `AVSpeechSynthesizer`,
/// Windows `Windows.Media.SpeechSynthesis`/SAPI, and web the Web Speech API — those
/// FFI adapters are not linked yet and report `Unavailable` instead of silence.
pub struct OsTts {
    child: Mutex<Option<Child>>,
}

impl Default for OsTts {
    fn default() -> Self {
        Self { child: Mutex::new(None) }
    }
}

impl OsTts {
    fn take_child(&self) -> Option<Child> {
        self.child.lock().ok().and_then(|mut guard| guard.take())
    }
}

impl TtsEngine for OsTts {
    fn kind(&self) -> EngineKind {
        EngineKind::Native
    }

    fn speak(&mut self, text: &str) -> Result<(), LanguageError> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        self.stop();
        #[cfg(target_os = "linux")]
        {
            let mut last_error = None;
            for &(program, prefix) in LINUX_TTS {
                match Command::new(program)
                    .args(prefix)
                    .arg(text)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(child) => {
                        if let Ok(mut slot) = self.child.lock() {
                            *slot = Some(child);
                        }
                        return Ok(());
                    }
                    Err(error) => last_error = Some(error),
                }
            }
            return Err(LanguageError::Unavailable(format!(
                "No speech program found (install speech-dispatcher or espeak-ng): {}",
                last_error.map_or_else(|| "unknown".to_string(), |e| e.to_string())
            )));
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = text;
            Err(LanguageError::Unavailable(
                "Native voices are not linked on this platform yet; a neural voice pack can be installed instead".to_string(),
            ))
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.take_child() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn is_speaking(&self) -> bool {
        let Ok(mut slot) = self.child.lock() else { return false };
        match slot.as_mut().and_then(|child| child.try_wait().ok().flatten().map(|_| ())) {
            Some(()) => false,
            None => slot.is_some(),
        }
    }
}

/// The dictation adapter. macOS would be `SFSpeechRecognizer` (on-device) /
/// `SpeechAnalyzer`, Windows `Windows.Media.SpeechRecognition`, web the Web Speech
/// API; the ONNX adapter would be a lazy Moonshine session. None are linked yet, so
/// listening reports `Unavailable` and the editor shows that reason.
pub struct OsStt;

impl Default for OsStt {
    fn default() -> Self {
        Self
    }
}

impl SttEngine for OsStt {
    fn kind(&self) -> EngineKind {
        EngineKind::Native
    }

    fn start_listening(&mut self) -> Result<(), LanguageError> {
        Err(LanguageError::Unavailable(
            "Dictation is not linked on this platform yet; an offline dictation pack can be installed instead".to_string(),
        ))
    }

    fn stop(&mut self) {}

    fn is_listening(&self) -> bool {
        false
    }
}

/// A diagnostic's squiggle colour family on paper, by engine kind + diagnostic kind —
/// spelling in red, grammar in blue, whatever the engine. (In `theme.rs` colour
/// tokens; this only chooses which row.)
pub const fn squiggle_is_spelling(kind: DiagnosticKind) -> bool {
    matches!(kind, DiagnosticKind::Spell)
}

#[cfg(test)]
mod tests {
    use super::*;
    use everyword_core::{StyleSet, transition_model_pack, ModelPackEvent};

    #[test]
    fn platform_defaults_follow_the_matrix() {
        let cases = [
            ("macos native", Platform::MacOs, GrammarBackend::Native),
            ("windows native", Platform::Windows, GrammarBackend::Native),
            ("linux rules", Platform::Linux, GrammarBackend::Rules),
            ("web rules", Platform::Web, GrammarBackend::Rules),
            ("other rules", Platform::Other, GrammarBackend::Rules),
        ];
        for (name, platform, expected) in cases {
            assert_eq!(default_backend(platform), expected, "case: {name}");
        }
        assert_eq!(GrammarBackend::from_index(GrammarBackend::Onnx.index()), GrammarBackend::Onnx);
        assert_eq!(GrammarBackend::from_index(99), GrammarBackend::Rules);
    }

    #[test]
    fn grammar_engines_dispatch_honestly() {
        let mut doc = Document::new("d", "T", StyleSet::default_presets());
        let _ = doc.push_paragraph("body", "Teh cat.");
        let rules = AppGrammarEngine::Rules(RuleGrammarEngine::default());
        assert_eq!(rules.kind(), EngineKind::Rules);
        assert_eq!(rules.check_document(&doc).len(), 1, "the rule engine flags the misspelling");
        for engine in [AppGrammarEngine::Native, AppGrammarEngine::Onnx { pack_ready: true }, AppGrammarEngine::Onnx { pack_ready: false }] {
            assert!(engine.check_document(&doc).is_empty(), "{:?} is not linked yet", engine.kind());
        }
    }

    #[test]
    fn pack_states_read_the_vault() {
        let dir = tempfile::tempdir().expect("temp vault");
        let vault = Vault::open(dir.path()).expect("vault opens");
        assert!(pack_states(Some(&vault)).iter().all(|s| *s == ModelPackState::NotInstalled));
        let file = vault.model_pack_file(ModelPackId::Grammar);
        std::fs::create_dir_all(file.parent().expect("pack dir")).expect("pack dir creates");
        std::fs::write(&file, b"weights").expect("pack writes");
        let states = pack_states(Some(&vault));
        assert_eq!(states[0], ModelPackState::Ready);
        assert!(matches!(pack_states(None)[0], ModelPackState::Unavailable { .. }), "web holds no packs");
        assert_eq!(
            transition_model_pack(states[0].clone(), ModelPackEvent::Removed),
            ModelPackState::NotInstalled
        );
    }

    #[test]
    fn speech_adapters_report_availability_without_panicking() {
        let mut tts = OsTts::default();
        assert_eq!(tts.speak("   "), Ok(()), "empty text is a no-op everywhere");
        assert!(!tts.is_speaking());
        tts.stop();
        let mut stt = OsStt;
        assert!(matches!(stt.start_listening(), Err(LanguageError::Unavailable(_))));
        assert!(!stt.is_listening());
        stt.stop();
    }
}
