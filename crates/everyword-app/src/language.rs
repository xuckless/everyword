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
use parallax::gpui::Window;

/// The browser's own speech engines (the web row of the native matrix):
/// `speechSynthesis` for voices, `SpeechRecognition` for dictation, with the
/// final transcript handed back on request.
#[cfg(target_family = "wasm")]
mod web_speech {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(inline_js = r#"
        export function ewSpeak(text) {
            if (!('speechSynthesis' in window)) return false;
            window.speechSynthesis.speak(new SpeechSynthesisUtterance(text));
            return true;
        }
        export function ewSpeakCancel() { if ('speechSynthesis' in window) window.speechSynthesis.cancel(); }
        export function ewSpeaking() { return 'speechSynthesis' in window && window.speechSynthesis.speaking; }
        export function ewRecAvailable() { return !!(window.SpeechRecognition || window.webkitSpeechRecognition); }
        export function ewRecStart() {
            const Ctor = window.SpeechRecognition || window.webkitSpeechRecognition;
            if (!Ctor) return false;
            window.__ewRec = new Ctor();
            window.__ewRec.lang = 'en-US';
            window.__ewRec.interimResults = false;
            window.__ewRec.continuous = true;
            window.__ewTranscript = '';
            window.__ewRec.onresult = (event) => {
                let text = '';
                for (let i = event.resultIndex; i < event.results.length; i++) {
                    if (event.results[i].isFinal) text += event.results[i][0].transcript;
                }
                if (text) window.__ewTranscript = (window.__ewTranscript + ' ' + text).trim();
            };
            window.__ewRec.onerror = () => { window.__ewRecActive = false; };
            window.__ewRec.onend = () => { window.__ewRecActive = false; };
            try { window.__ewRec.start(); window.__ewRecActive = true; return true; } catch (e) { return false; }
        }
        export function ewRecStop() { if (window.__ewRec) { try { window.__ewRec.stop(); } catch (e) {} } window.__ewRecActive = false; }
        export function ewRecActive() { return !!window.__ewRecActive; }
        export function ewTakeTranscript() { const t = window.__ewTranscript || ''; window.__ewTranscript = ''; return t; }
    "#)]
    extern "C" {
        #[wasm_bindgen(js_name = ewSpeak)]
        pub fn speak(text: &str) -> bool;
        #[wasm_bindgen(js_name = ewSpeakCancel)]
        pub fn cancel();
        #[wasm_bindgen(js_name = ewSpeaking)]
        pub fn speaking() -> bool;
        #[wasm_bindgen(js_name = ewRecAvailable)]
        pub fn recognition_available() -> bool;
        #[wasm_bindgen(js_name = ewRecStart)]
        pub fn recognition_start() -> bool;
        #[wasm_bindgen(js_name = ewRecStop)]
        pub fn recognition_stop();
        #[wasm_bindgen(js_name = ewRecActive)]
        pub fn recognition_active() -> bool;
        #[wasm_bindgen(js_name = ewTakeTranscript)]
        pub fn take_transcript() -> String;
    }
}

/// macOS native adapters behind the core traits: `NSSpellChecker` for
/// diagnostics, `AVSpeechSynthesizer` for voices, and `SFSpeechRecognizer`
/// (with an `AVAudioEngine` input tap) for dictation. All ObjC calls are
/// `unsafe` by construction of the bindings; each public fn states its reason
/// on failure instead of returning empty results.
#[cfg(target_os = "macos")]
pub(crate) mod macos_native {
    use std::sync::{Arc, Mutex};

    use everyword_core::{BlockKind, DiagnosticKind, DocPos, Document, EngineKind, TextDiagnostic};
    use objc2::AnyThread as _;
    use objc2::rc::Retained;
    use objc2_app_kit::NSSpellChecker;
    use objc2_avf_audio::{AVAudioEngine, AVSpeechSynthesizer, AVSpeechUtterance};
    use objc2_foundation::{NSLocale, NSString, NSTextCheckingType};
    use objc2_speech::{
        SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask,
        SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus,
    };

    /// Byte offset per UTF-16 code-unit offset (AppKit ranges are UTF-16;
    /// document positions are UTF-8 bytes).
    fn utf16_to_byte_map(text: &str) -> Vec<usize> {
        let mut map = vec![0usize];
        for (byte, ch) in text.char_indices() {
            for _ in 0..ch.len_utf16() {
                map.push(byte + ch.len_utf8());
            }
        }
        map.push(text.len());
        map
    }

    /// NSSpellChecker over every prose unit: spelling and grammar results from
    /// one `checkString` pass, suggestions from the result's own alternatives.
    pub fn check_document(doc: &Document) -> Vec<TextDiagnostic> {
        let mut out = Vec::new();
        unsafe {
            let checker = NSSpellChecker::sharedSpellChecker();
            let tag = NSSpellChecker::uniqueSpellDocumentTag();
            for (block_idx, block) in doc.blocks.iter().enumerate() {
                match &block.kind {
                    BlockKind::Code(_) | BlockKind::Math(_) | BlockKind::Image(_) | BlockKind::Divider | BlockKind::TableOfContents(_) => continue,
                    _ => {}
                }
                let cells = match &block.kind {
                    BlockKind::Table(table) => table.cell_count(),
                    _ => 1,
                };
                for cell_idx in 0..cells {
                    let text = block.cell_text(cell_idx);
                    if text.trim().is_empty() {
                        continue;
                    }
                    let ns_text = NSString::from_str(&text);
                    let utf16_len = ns_text.length();
                    let results = checker.checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                        &ns_text,
                        objc2_foundation::NSRange { location: 0, length: utf16_len },
                        (NSTextCheckingType::Spelling | NSTextCheckingType::Grammar).0,
                        None,
                        tag,
                        None,
                        std::ptr::null_mut(),
                    );
                    let byte_map = utf16_to_byte_map(&text);
                    let at = |utf16: usize| -> usize { byte_map.get(utf16).copied().unwrap_or(text.len()) };
                    for result in results.iter() {
                        let range = result.range();
                        let start = at(range.location);
                        let end = at(range.location + range.length);
                        if start >= end || end > text.len() {
                            continue;
                        }
                        let spelling = result.resultType().contains(NSTextCheckingType::Spelling);
                        let mut suggestions: Vec<String> = Vec::new();
                        if let Some(replacement) = result.replacementString() {
                            suggestions.push(replacement.to_string());
                        }
                        if let Some(alternatives) = result.alternativeStrings() {
                            suggestions.extend(alternatives.iter().map(|s| s.to_string()));
                        }
                        if suggestions.is_empty() {
                            let guesses = checker.guessesForWordRange_inString_language_inSpellDocumentWithTag(
                                range,
                                &ns_text,
                                None,
                                tag,
                            );
                            if let Some(guesses) = guesses {
                                suggestions.extend(guesses.iter().map(|s| s.to_string()));
                            }
                        }
                        out.push(TextDiagnostic {
                            start: DocPos::cell(block_idx, cell_idx, start),
                            end: DocPos::cell(block_idx, cell_idx, end),
                            kind: if spelling { DiagnosticKind::Spell } else { DiagnosticKind::Grammar },
                            message: if spelling { "Spelling" } else { "Grammar" }.to_string(),
                            suggestions,
                            engine: EngineKind::Native,
                        });
                    }
                }
            }
            checker.closeSpellDocumentWithTag(tag);
        }
        out
    }

    /// The macOS system voice, kept alive for the synthesizer's delegate-free
    /// queue (the utterance retains itself until spoken).
    pub struct MacSynth {
        synth: Retained<AVSpeechSynthesizer>,
    }

    impl MacSynth {
        pub fn new() -> Self {
            Self { synth: unsafe { AVSpeechSynthesizer::new() } }
        }

        pub fn speak(&self, text: &str) {
            unsafe {
                self.synth.stopSpeakingAtBoundary(objc2_avf_audio::AVSpeechBoundary::Immediate);
                let utterance = AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(text));
                self.synth.speakUtterance(&utterance);
            }
        }

        pub fn stop(&self) {
            unsafe {
                self.synth.stopSpeakingAtBoundary(objc2_avf_audio::AVSpeechBoundary::Immediate);
            }
        }

        pub fn is_speaking(&self) -> bool {
            unsafe { self.synth.isSpeaking() }
        }
    }

    /// A live recognition: audio engine feeding the request, task writing the
    /// latest transcript into shared text the editor polls on stop.
    pub struct MacRecognizer {
        engine: Retained<AVAudioEngine>,
        request: Retained<SFSpeechAudioBufferRecognitionRequest>,
        task: Retained<SFSpeechRecognitionTask>,
        transcript: Arc<Mutex<String>>,
        active: bool,
    }

    impl MacRecognizer {
        pub fn start() -> Result<Self, String> {
            unsafe {
                match SFSpeechRecognizer::authorizationStatus() {
                    SFSpeechRecognizerAuthorizationStatus::Authorized => {}
                    SFSpeechRecognizerAuthorizationStatus::NotDetermined => {
                        let handler = block2::RcBlock::new(|_: SFSpeechRecognizerAuthorizationStatus| {});
                        SFSpeechRecognizer::requestAuthorization(&handler);
                        return Err("Speech recognition permission was requested — approve it, then Dictate again".to_string());
                    }
                    _ => {
                        return Err("Speech recognition is turned off (System Settings ▸ Privacy ▸ Speech Recognition)".to_string());
                    }
                }
                let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str("en-US"));
                let Some(recognizer) = SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale) else {
                    return Err("No speech recognizer for en-US".to_string());
                };
                if !recognizer.isAvailable() {
                    return Err("Speech recognition is not available right now".to_string());
                }
                let engine = AVAudioEngine::new();
                let input = engine.inputNode();
                let format = input.outputFormatForBus(0);
                let request = SFSpeechAudioBufferRecognitionRequest::new();
                request.setShouldReportPartialResults(true);
                let transcript = Arc::new(Mutex::new(String::new()));
                {
                    let request_tap = request.clone();
                    let tap = block2::RcBlock::new(move |buffer: std::ptr::NonNull<objc2_avf_audio::AVAudioPCMBuffer>, _when: std::ptr::NonNull<objc2_avf_audio::AVAudioTime>| unsafe {
                        request_tap.appendAudioPCMBuffer(buffer.as_ref());
                    });
                    input.installTapOnBus_bufferSize_format_block(0, 1024, Some(&format), block2::RcBlock::as_ptr(&tap));
                }
                let transcript_handler = transcript.clone();
                let handler = block2::RcBlock::new(move |result: *mut SFSpeechRecognitionResult, _error: *mut objc2_foundation::NSError| unsafe {
                    if !result.is_null() && let Ok(mut slot) = transcript_handler.lock() {
                        *slot = (*result).bestTranscription().formattedString().to_string();
                    }
                });
                let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler);
                engine.prepare();
                engine.startAndReturnError().map_err(|e| format!("Audio engine: {e}"))?;
                Ok(Self { engine, request, task, transcript, active: true })
            }
        }

        pub fn transcript(&self) -> String {
            self.transcript.lock().map(|slot| slot.clone()).unwrap_or_default()
        }

        pub fn is_active(&self) -> bool {
            self.active
        }

        pub fn stop(&mut self) {
            self.active = false;
            unsafe {
                self.engine.stop();
                self.engine.inputNode().removeTapOnBus(0);
                self.request.endAudio();
                self.task.finish();
            }
        }
    }
}

/// Windows native adapters behind the core traits: the COM spell checker
/// (`ISpellChecker`), WinRT `SpeechSynthesizer` for voices (rendered to WAV
/// bytes the OS player plays), and WinRT `SpeechRecognizer` continuous
/// sessions for dictation. Every failure names its reason; nothing here
///pretends an engine answered when it did not.
#[cfg(target_os = "windows")]
pub(crate) mod windows_native {
    use std::sync::{Arc, Mutex};

    use everyword_core::{BlockKind, DiagnosticKind, DocPos, Document, EngineKind, TextDiagnostic};
    use windows::core::{HSTRING, Interface, PCWSTR};
    use windows::Foundation::{AsyncStatus, TypedEventHandler};
    use windows::Media::SpeechRecognition::{
        SpeechContinuousRecognitionResultGeneratedEventArgs, SpeechContinuousRecognitionSession, SpeechRecognizer,
    };
    use windows::Media::SpeechSynthesis::{SpeechSynthesisStream, SpeechSynthesizer};
    use windows::Storage::Streams::{DataReader, IInputStream};
    use windows::Win32::Globalization::{
        CORRECTIVE_ACTION, CORRECTIVE_ACTION_DELETE, CORRECTIVE_ACTION_REPLACE, IEnumSpellingError, ISpellCheckerFactory, ISpellingError,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoInitializeEx};

    /// CLSID_SpellCheckerFactory from spellcheck.h (verified against the SDK header).
    const CLSID_SPELLER_FACTORY: windows::core::GUID = windows::core::GUID::from_u128(0x7AB36653_1796_484B_BDFA_E74F1DB7C1DC);

    fn utf16_to_byte_map(text: &str) -> Vec<usize> {
        let mut map = vec![0usize];
        for (byte, ch) in text.char_indices() {
            for _ in 0..ch.len_utf16() {
                map.push(byte + ch.len_utf8());
            }
        }
        map.push(text.len());
        map
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn pwstr_to_string(ptr: windows::core::PWSTR) -> String {
        unsafe {
            if ptr.is_null() {
                return String::new();
            }
            let text = ptr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(ptr.as_ptr() as *const core::ffi::c_void));
            text
        }
    }

    /// The COM spell checker over every prose unit. COM is initialized for the
    /// calling thread (multithreaded model, the checker's requirement), the
    /// factory creates an en-US checker, and each error becomes a diagnostic
    /// with the API's own corrective action applied to its suggestions.
    pub fn check_document(doc: &Document) -> Vec<TextDiagnostic> {
        let mut out = Vec::new();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: ISpellCheckerFactory = match CoCreateInstance(&CLSID_SPELLER_FACTORY, None, CLSCTX_INPROC_SERVER) {
                Ok(factory) => factory,
                Err(_) => return out,
            };
            let lang = wide("en-US");
            if !factory.IsSupported(PCWSTR(lang.as_ptr())).map(|supported| supported.as_bool()).unwrap_or(false) {
                return out;
            }
            let Ok(checker) = factory.CreateSpellChecker(PCWSTR(lang.as_ptr())) else {
                return out;
            };
            for (block_idx, block) in doc.blocks.iter().enumerate() {
                match &block.kind {
                    BlockKind::Code(_) | BlockKind::Math(_) | BlockKind::Image(_) | BlockKind::Divider | BlockKind::TableOfContents(_) => continue,
                    _ => {}
                }
                let cells = match &block.kind {
                    BlockKind::Table(table) => table.cell_count(),
                    _ => 1,
                };
                for cell_idx in 0..cells {
                    let text = block.cell_text(cell_idx);
                    if text.trim().is_empty() {
                        continue;
                    }
                    let wide_text = wide(&text);
                    let Ok(errors) = checker.Check(PCWSTR(wide_text.as_ptr())) else { continue };
                    let byte_map = utf16_to_byte_map(&text);
                    let at = |utf16: usize| -> usize { byte_map.get(utf16).copied().unwrap_or(text.len()) };
                    loop {
                        let mut error: Option<ISpellingError> = None;
                        let hr = errors.Next(&mut error);
                        if hr.is_err() || error.is_none() {
                            break;
                        }
                        let error = error.expect("present when Next succeeded");
                        let (Ok(start), Ok(len)) = (error.StartIndex(), error.Length()) else { continue };
                        let (start, end) = (at(start as usize), at(start as usize + len as usize));
                        if start >= end || end > text.len() {
                            continue;
                        }
                        let action = error.CorrectiveAction().unwrap_or(CORRECTIVE_ACTION(0));
                        let mut suggestions: Vec<String> = Vec::new();
                        match action {
                            a if a == CORRECTIVE_ACTION_DELETE => suggestions.push(String::new()),
                            a if a == CORRECTIVE_ACTION_REPLACE => {
                                if let Ok(replacement) = error.Replacement() {
                                    suggestions.push(pwstr_to_string(replacement));
                                }
                            }
                            _ => {
                                let word: String = text[start..end].to_string();
                                let wide_word = wide(&word);
                                if let Ok(enum_string) = checker.Suggest(PCWSTR(wide_word.as_ptr())) {
                                    loop {
                                        let mut buffer = [windows::core::PWSTR::null()];
                                        let mut fetched = 0u32;
                                        let hr = enum_string.Next(&mut buffer, Some(&mut fetched));
                                        if hr.is_err() || fetched == 0 || buffer[0].is_null() {
                                            break;
                                        }
                                        suggestions.push(pwstr_to_string(buffer[0]));
                                    }
                                }
                            }
                        }
                        if suggestions.is_empty() {
                            continue;
                        }
                        out.push(TextDiagnostic {
                            start: DocPos::cell(block_idx, cell_idx, start),
                            end: DocPos::cell(block_idx, cell_idx, end),
                            kind: DiagnosticKind::Spell,
                            message: "Spelling".to_string(),
                            suggestions,
                            engine: EngineKind::Native,
                        });
                    }
                }
            }
        }
        out
    }

    /// Spins until a WinRT async operation leaves Started (these futures have
    /// no executor to await on the UI thread), then surfaces its error.
    macro_rules! wait_done {
        ($op:expr) => {
            loop {
                match $op.Status() {
                    Ok(AsyncStatus::Started) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    Ok(_) => break,
                    Err(e) => return Err(e.to_string()),
                }
            }
        };
    }
    use wait_done;

    /// Renders text with the system voice to WAV bytes.
    pub fn synthesize(text: &str) -> Result<Vec<u8>, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let synthesizer = SpeechSynthesizer::new().map_err(|e| e.to_string())?;
            let operation = synthesizer
                .SynthesizeTextToStreamAsync(&HSTRING::from(text))
                .map_err(|e| e.to_string())?;
            wait_done!(operation);
            let stream: SpeechSynthesisStream = operation.GetResults().map_err(|e| e.to_string())?;
            let size = stream.Size().map_err(|e| e.to_string())? as usize;
            let input_stream: IInputStream = stream.cast().map_err(|e| e.to_string())?;
            let reader = DataReader::CreateDataReader(&input_stream).map_err(|e| e.to_string())?;
            let mut bytes = vec![0u8; size];
            reader.ReadBytes(&mut bytes).map_err(|e| e.to_string())?;
            Ok(bytes)
        }
    }

    /// A live continuous-recognition session writing final text into shared
    /// storage the editor takes on stop.
    pub struct WinRecognizer {
        session: SpeechContinuousRecognitionSession,
        transcript: Arc<Mutex<String>>,
        active: Arc<std::sync::atomic::AtomicBool>,
    }

    impl WinRecognizer {
        pub fn start() -> Result<Self, String> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let recognizer = SpeechRecognizer::new().map_err(|e| format!("No speech recognizer available: {e}"))?;
                let session = recognizer.ContinuousRecognitionSession().map_err(|e| e.to_string())?;
                let transcript = Arc::new(Mutex::new(String::new()));
                let captured = transcript.clone();
                let handler = TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionResultGeneratedEventArgs>::new(
                    move |_, args| {
                        let append = || -> windows::core::Result<()> {
                            let result = args.unwrap().Result()?;
                            let text = result.Text()?;
                            let heard = text.to_string_lossy();
                            if !heard.trim().is_empty()
                                && let Ok(mut slot) = captured.lock()
                            {
                                if !slot.is_empty() {
                                    slot.push(' ');
                                }
                                slot.push_str(heard.trim());
                            }
                            Ok(())
                        };
                        let _ = append();
                        Ok(())
                    },
                );
                session.ResultGenerated(&handler).map_err(|e| e.to_string())?;
                let operation = session.StartAsync().map_err(|e| e.to_string())?;
                // IAsyncAction has the same Started-polling shape.
                loop {
                    match operation.Status() {
                        Ok(AsyncStatus::Started) => std::thread::sleep(std::time::Duration::from_millis(5)),
                        Ok(_) => break,
                        Err(e) => return Err(e.to_string()),
                    }
                }
                let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
                Ok(Self { session, transcript, active })
            }
        }

        pub fn transcript(&self) -> String {
            self.transcript.lock().map(|slot| slot.clone()).unwrap_or_default()
        }

        pub fn is_active(&self) -> bool {
            self.active.load(std::sync::atomic::Ordering::SeqCst)
        }

        pub fn stop(&self) {
            self.active.store(false, std::sync::atomic::Ordering::SeqCst);
            let _ = self.session.StopAsync();
        }
    }
}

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
    /// Lazy `ort` session over the grammar pack; `None` until the pack is
    /// installed and loaded, in which case this backend checks nothing (the
    /// picker note says why; the user can fall back to Built-in rules).
    Onnx { engine: Option<std::sync::Arc<crate::ai::GecOnnx>>, user_words: Vec<String> },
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
            Self::Onnx { engine: Some(engine), user_words } => engine.check_document(doc, user_words),
            Self::Onnx { engine: None, .. } => Vec::new(),
        }
    }
}

/// The native spellchecker adapters. macOS: `NSSpellChecker.sharedSpellChecker`
/// (`checkString:options:` + `guessesForWord:`); Windows: `ISpellChecker` via COM
/// (`SpellCheck`/`Suggest`); web has no canvas spellcheck. None are linked yet, so
/// this returns nothing rather than borrowing another engine's answers.
fn native_check_document(_doc: &Document) -> Vec<TextDiagnostic> {
    #[cfg(target_os = "macos")]
    return macos_native::check_document(_doc);
    #[cfg(target_os = "windows")]
    return windows_native::check_document(_doc);
    #[allow(unreachable_code)]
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

/// Programs that play a WAV file, tried in order, as data: the neural voice
/// pack renders audio itself and the OS only has to play the result.
#[cfg(target_os = "linux")]
const WAV_PLAYERS: &[(&str, &[&str])] = &[("pw-play", &[]), ("paplay", &[]), ("aplay", &[]), ("ffplay", &["-nodisp", "-autoexit"])];
#[cfg(target_os = "macos")]
const WAV_PLAYERS: &[(&str, &[&str])] = &[("afplay", &[])];
#[cfg(target_os = "windows")]
const WAV_PLAYERS: &[(&str, &[&str])] = &[("cmd", &["/C", "start", ""])];
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
const WAV_PLAYERS: &[(&str, &[&str])] = &[];

/// The text-to-speech adapter. With the neural voice pack installed it speaks
/// with Phonon (rendered to WAV, played by the OS player); otherwise Linux
/// speaks through speech-dispatcher/espeak when installed (0 MB bundled), and
/// other platforms report `Unavailable` until their native voice is linked.
pub struct OsTts {
    child: Mutex<Option<Child>>,
    phonon: Option<std::sync::Arc<crate::ai::PhononTts>>,
    phonon_error: Option<String>,
    #[cfg(target_os = "macos")]
    mac_synth: Option<macos_native::MacSynth>,
}

impl Default for OsTts {
    fn default() -> Self {
        Self {
            child: Mutex::new(None),
            phonon: None,
            phonon_error: None,
            #[cfg(target_os = "macos")]
            mac_synth: None,
        }
    }
}

impl OsTts {
    /// macOS system voice (`AVSpeechSynthesizer`), created on first use.
    #[cfg(target_os = "macos")]
    fn macos_speak(&mut self, text: &str) {
        let synth = self.mac_synth.get_or_insert_with(macos_native::MacSynth::new);
        synth.speak(text);
    }
}

impl OsTts {
    fn take_child(&self) -> Option<Child> {
        self.child.lock().ok().and_then(|mut guard| guard.take())
    }

    /// Loads the neural voice pack from its vault directory on first use.
    /// Returns true when a voice engine is live afterwards.
    pub fn ensure_phonon(&mut self, dir: &std::path::Path) -> bool {
        if self.phonon.is_some() {
            return true;
        }
        if self.phonon_error.is_some() {
            return false;
        }
        match crate::ai::PhononTts::load(dir) {
            Ok(engine) => {
                self.phonon = Some(std::sync::Arc::new(engine));
                true
            }
            Err(reason) => {
                self.phonon_error = Some(reason);
                false
            }
        }
    }

    pub fn has_phonon(&self) -> bool {
        self.phonon.is_some()
    }

    pub fn phonon_arc(&self) -> Option<std::sync::Arc<crate::ai::PhononTts>> {
        self.phonon.clone()
    }

    pub fn phonon_error(&self) -> Option<&str> {
        self.phonon_error.as_deref()
    }

    /// Writes synthesized WAV bytes to the temp file every read-aloud uses and
    /// starts the OS player on it.
    pub fn write_and_play(&mut self, wav: &[u8]) -> Result<std::path::PathBuf, LanguageError> {
        let path = std::env::temp_dir().join("everyword-read-aloud.wav");
        std::fs::write(&path, wav).map_err(|e| LanguageError::Failed(format!("{}: {e}", path.display())))?;
        self.play_wav(&path)?;
        Ok(path)
    }

    fn play_wav(&mut self, path: &std::path::Path) -> Result<(), LanguageError> {
        self.stop();
        let mut last_error = None;
        for &(program, prefix) in WAV_PLAYERS {
            match Command::new(program).args(prefix).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(child) => {
                    if let Ok(mut slot) = self.child.lock() {
                        *slot = Some(child);
                    }
                    return Ok(());
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(LanguageError::Unavailable(format!(
            "No audio player found to play the synthesized voice (install pw-play or paplay): {}",
            last_error.map_or_else(|| "no player configured for this platform".to_string(), |e| e.to_string())
        )))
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
        // The editor's read-aloud synthesizes on a background thread when a
        // pack is live; this synchronous arm keeps the trait honest for any
        // other caller.
        if let Some(engine) = self.phonon.clone() {
            let wav = engine.synthesize_wav(text).map_err(LanguageError::Failed)?;
            self.write_and_play(&wav)?;
            return Ok(());
        }
        self.stop();
        #[cfg(target_os = "macos")]
        {
            self.macos_speak(text);
            return Ok(());
        }
        #[cfg(target_os = "windows")]
        {
            let wav = windows_native::synthesize(text).map_err(LanguageError::Failed)?;
            self.write_and_play(&wav)?;
            return Ok(());
        }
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
            Err(LanguageError::Unavailable(format!(
                "No speech program found (install speech-dispatcher or espeak-ng): {}",
                last_error.map_or_else(|| "unknown".to_string(), |e| e.to_string())
            )))
        }
        #[cfg(target_family = "wasm")]
        {
            return if web_speech::speak(text) {
                Ok(())
            } else {
                Err(LanguageError::Unavailable(
                    "This browser has no speech synthesis (Web Speech API unavailable)".to_string(),
                ))
            };
        }
        #[cfg(not(any(target_os = "linux", target_family = "wasm")))]
        {
            let _ = text;
            Err(LanguageError::Unavailable(
                "Native voices are not linked on this platform yet; a neural voice pack can be installed instead".to_string(),
            ))
        }
    }

    fn stop(&mut self) {
        #[cfg(target_family = "wasm")]
        web_speech::cancel();
        #[cfg(target_os = "macos")]
        if let Some(synth) = &self.mac_synth {
            synth.stop();
        }
        if let Some(mut child) = self.take_child() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn is_speaking(&self) -> bool {
        #[cfg(target_family = "wasm")]
        if web_speech::speaking() {
            return true;
        }
        #[cfg(target_os = "macos")]
        if self.mac_synth.as_ref().is_some_and(|synth| synth.is_speaking()) {
            return true;
        }
        let Ok(mut slot) = self.child.lock() else { return false };
        match slot.as_mut().and_then(|child| child.try_wait().ok().flatten().map(|_| ())) {
            Some(()) => false,
            None => slot.is_some(),
        }
    }
}

/// Audio recorders that write 16 kHz mono WAV, tried in order, as data.
#[cfg(target_os = "linux")]
const RECORDERS: &[(&str, &[&str])] = &[
    ("pw-record", &["--rate", "16000", "--channels", "1", "--format", "s16"]),
    ("parecord", &["--rate=16000", "--channels=1", "--format=s16le", "--file-format=wav"]),
    ("arecord", &["-f", "S16_LE", "-r", "16000", "-c", "1"]),
    ("sox", &["-d", "-r", "16000", "-c", "1", "-b", "16", "-e", "signed-integer"]),
];
#[cfg(target_os = "macos")]
const RECORDERS: &[(&str, &[&str])] = &[("sox", &["-d", "-r", "16000", "-c", "1", "-b", "16", "-e", "signed-integer"])];
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const RECORDERS: &[(&str, &[&str])] = &[];

/// The dictation adapter. With the offline dictation pack installed it records
/// to a WAV through the OS recorder table and transcribes with Moonshine;
/// without a pack (or a recorder) listening reports `Unavailable`. The native
/// OS recognizers (macOS `SFSpeechRecognizer`, Windows
/// `Windows.Media.SpeechRecognition`, web) land in their own adapters.
pub struct OsStt {
    child: Mutex<Option<Child>>,
    moonshine: Option<std::sync::Arc<crate::ai::MoonshineStt>>,
    moonshine_error: Option<String>,
    recording: Option<std::path::PathBuf>,
    #[cfg(target_os = "macos")]
    mac_rec: Option<macos_native::MacRecognizer>,
    #[cfg(target_os = "windows")]
    win_rec: Option<windows_native::WinRecognizer>,
}

impl Default for OsStt {
    fn default() -> Self {
        Self {
            child: Mutex::new(None),
            moonshine: None,
            moonshine_error: None,
            recording: None,
            #[cfg(target_os = "macos")]
            mac_rec: None,
            #[cfg(target_os = "windows")]
            win_rec: None,
        }
    }
}

impl OsStt {
    /// Loads the offline dictation pack from its vault directory on first use.
    pub fn ensure_moonshine(&mut self, dir: &std::path::Path) -> bool {
        if self.moonshine.is_some() {
            return true;
        }
        if self.moonshine_error.is_some() {
            return false;
        }
        match crate::ai::MoonshineStt::load(dir) {
            Ok(engine) => {
                self.moonshine = Some(std::sync::Arc::new(engine));
                true
            }
            Err(reason) => {
                self.moonshine_error = Some(reason);
                false
            }
        }
    }

    pub fn has_moonshine(&self) -> bool {
        self.moonshine.is_some()
    }

    pub fn moonshine_arc(&self) -> Option<std::sync::Arc<crate::ai::MoonshineStt>> {
        self.moonshine.clone()
    }

    pub fn moonshine_error(&self) -> Option<&str> {
        self.moonshine_error.as_deref()
    }

    /// The recorded samples, once recording has stopped (the recorder is
    /// killed first by `stop`, so its final bytes are on disk).
    pub fn take_samples(&mut self) -> Option<Vec<f32>> {
        let path = self.recording.take()?;
        let bytes = std::fs::read(&path).ok()?;
        crate::ai::decode_wav_to_16k(&bytes).ok()
    }
}

impl SttEngine for OsStt {
    fn kind(&self) -> EngineKind {
        EngineKind::Native
    }

    fn start_listening(&mut self) -> Result<(), LanguageError> {
        #[cfg(target_family = "wasm")]
        {
            return if web_speech::recognition_available() && web_speech::recognition_start() {
                Ok(())
            } else {
                Err(LanguageError::Unavailable(
                    "This browser has no speech recognition (Web Speech API unavailable)".to_string(),
                ))
            };
        }
        #[cfg(target_os = "macos")]
        if self.moonshine.is_none() && self.mac_rec.is_none() {
            return match macos_native::MacRecognizer::start() {
                Ok(recognizer) => {
                    self.mac_rec = Some(recognizer);
                    Ok(())
                }
                Err(reason) => Err(LanguageError::Unavailable(reason)),
            };
        }
        #[cfg(target_os = "windows")]
        if self.moonshine.is_none() && self.win_rec.is_none() {
            return match windows_native::WinRecognizer::start() {
                Ok(recognizer) => {
                    self.win_rec = Some(recognizer);
                    Ok(())
                }
                Err(reason) => Err(LanguageError::Unavailable(reason)),
            };
        }
        #[cfg(not(target_family = "wasm"))]
        if self.moonshine.is_none() {
            return Err(LanguageError::Unavailable(
                "Dictation needs the offline dictation pack (or a linked system recognizer)".to_string(),
            ));
        }
        if self.is_listening() {
            return Ok(());
        }
        let path = std::env::temp_dir().join("everyword-dictation.wav");
        let mut last_error = None;
        for &(program, args) in RECORDERS {
            match Command::new(program).args(args).arg(&path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(child) => {
                    if let Ok(mut slot) = self.child.lock() {
                        *slot = Some(child);
                    }
                    self.recording = Some(path);
                    return Ok(());
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(LanguageError::Unavailable(format!(
            "No audio recorder found (install pw-record, parecord, arecord or sox): {}",
            last_error.map_or_else(|| "no recorder configured for this platform".to_string(), |e| e.to_string())
        )))
    }

    fn stop(&mut self) {
        #[cfg(target_family = "wasm")]
        web_speech::recognition_stop();
        #[cfg(target_os = "macos")]
        if let Some(recognizer) = &mut self.mac_rec {
            recognizer.stop();
        }
        #[cfg(target_os = "windows")]
        if let Some(recognizer) = &self.win_rec {
            recognizer.stop();
        }
        if let Ok(mut slot) = self.child.lock()
            && let Some(mut child) = slot.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn is_listening(&self) -> bool {
        #[cfg(target_family = "wasm")]
        if web_speech::recognition_active() {
            return true;
        }
        #[cfg(target_os = "macos")]
        if self.mac_rec.as_ref().is_some_and(|rec| rec.is_active()) {
            return true;
        }
        #[cfg(target_os = "windows")]
        if self.win_rec.as_ref().is_some_and(|rec| rec.is_active()) {
            return true;
        }
        let Ok(mut slot) = self.child.lock() else { return false };
        match slot.as_mut().and_then(|child| child.try_wait().ok().flatten().map(|_| ())) {
            Some(()) => false,
            None => slot.is_some(),
        }
    }

    fn take_transcript(&mut self) -> Option<String> {
        #[cfg(target_family = "wasm")]
        {
            let text = web_speech::take_transcript();
            return (!text.trim().is_empty()).then_some(text);
        }
        #[cfg(target_os = "macos")]
        if let Some(recognizer) = self.mac_rec.take() {
            let text = recognizer.transcript();
            return (!text.trim().is_empty()).then_some(text);
        }
        #[cfg(target_os = "windows")]
        if let Some(recognizer) = self.win_rec.take() {
            let text = recognizer.transcript();
            return (!text.trim().is_empty()).then_some(text);
        }
        #[cfg(not(target_family = "wasm"))]
        None
    }
}

/// A diagnostic's squiggle colour family on paper, by engine kind + diagnostic kind —
/// spelling in red, grammar in blue, whatever the engine. (In `theme.rs` colour
/// tokens; this only chooses which row.)
pub const fn squiggle_is_spelling(kind: DiagnosticKind) -> bool {
    matches!(kind, DiagnosticKind::Spell)
}

fn pack_index(id: ModelPackId) -> usize {
    ModelPackId::ALL.iter().position(|p| *p == id).unwrap_or(0)
}

/// Drains every queued download message: the latest progress percent and the terminal
/// result when the worker has finished (a disconnect without Done is a failure). Each
/// pack polls its own channel, so interleaved downloads drain independently.
fn drain_download_msgs(
    rx: &std::sync::mpsc::Receiver<crate::ai::DownloadMsg>,
) -> (Option<u8>, Option<Result<(), String>>) {
    let mut pct: Option<u8> = None;
    let mut finished: Option<Result<(), String>> = None;
    loop {
        match rx.try_recv() {
            Ok(crate::ai::DownloadMsg::Progress(p)) => pct = Some(p),
            Ok(crate::ai::DownloadMsg::Done(result)) => finished = Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => break,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                finished = Some(Err("download stopped unexpectedly".to_string()));
                break;
            }
        }
    }
    (pct, finished)
}

impl crate::EditorShell {
    /// Recomputes the squiggles from the selected backend. Called from the single
    /// mutation path (`EditorShell::edit`), after undo/redo, and once at open.
    pub(crate) fn refresh_diagnostics(&mut self) {
        let engine = match self.grammar_backend {
            GrammarBackend::Rules => {
                AppGrammarEngine::Rules(RuleGrammarEngine::new(self.user_words.iter().cloned()))
            }
            GrammarBackend::Native => AppGrammarEngine::Native,
            GrammarBackend::Onnx => AppGrammarEngine::Onnx {
                engine: self.ensure_gec(),
                user_words: self.user_words.clone(),
            },
        };
        self.diagnostics = engine.check_document(&self.document).into();
    }

    /// The grammar-pack session, loaded on first use once the pack is installed.
    /// A load failure is remembered (and surfaced when the backend is picked)
    /// instead of retrying a broken session on every keystroke.
    fn ensure_gec(&mut self) -> Option<std::sync::Arc<crate::ai::GecOnnx>> {
        if let Some(engine) = &self.gec {
            return Some(engine.clone());
        }
        if self.gec_error.is_some() || !matches!(self.model_packs[pack_index(ModelPackId::Grammar)], ModelPackState::Ready) {
            return None;
        }
        let dir = self.vault.as_ref().map(|vault| vault.model_pack_dir(ModelPackId::Grammar))?;
        match crate::ai::GecOnnx::load(&dir) {
            Ok(engine) => {
                let engine = std::sync::Arc::new(engine);
                self.gec = Some(engine.clone());
                Some(engine)
            }
            Err(reason) => {
                self.gec_error = Some(reason);
                None
            }
        }
    }

    pub(crate) fn set_grammar_backend(
        &mut self,
        backend: GrammarBackend,
        cx: &mut parallax::gpui::Context<Self>,
    ) {
        self.grammar_backend = backend;
        if matches!(backend, GrammarBackend::Onnx) {
            let _ = self.ensure_gec();
            if let Some(reason) = &self.gec_error {
                self.note(format!("The grammar pack could not start: {reason}"), cx);
            } else if !matches!(
                self.model_packs[pack_index(ModelPackId::Grammar)],
                ModelPackState::Ready
            ) {
                self.note(
                    "The grammar pack is not installed yet — Built-in rules keep checking meanwhile",
                    cx,
                );
            }
        }
        self.refresh_diagnostics();
        cx.notify();
    }

    /// Applies diagnostic `ix`'s first suggestion through the single mutation path.
    pub(crate) fn apply_diagnostic_fix(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut parallax::gpui::Context<Self>,
    ) {
        let Some(diagnostic) = self.diagnostics.get(ix).cloned() else {
            return;
        };
        let caret = self.edit(everyword_core::EditGroup::Discrete, cx, |doc| {
            everyword_core::apply_diagnostic(doc, &diagnostic)
        });
        if let Some(caret) = caret {
            self.set_caret(caret, window, cx);
        }
        cx.notify();
    }

    /// Teaches the checker a word: persists it in the vault dictionary and re-checks.
    pub(crate) fn learn_diagnostic_word(
        &mut self,
        ix: usize,
        cx: &mut parallax::gpui::Context<Self>,
    ) {
        let Some(diagnostic) = self.diagnostics.get(ix) else {
            return;
        };
        let word = diagnostic.flagged_text(&self.document);
        if word.is_empty()
            || self
                .user_words
                .iter()
                .any(|w| w.eq_ignore_ascii_case(&word))
        {
            return;
        }
        self.user_words.push(word.clone());
        self.user_words.sort();
        if let Some(vault) = &self.vault {
            let _ = vault.save_user_words(&self.user_words);
        }
        self.refresh_diagnostics();
        self.note(format!("“{word}” added to your dictionary"), cx);
    }

    /// Installs one ONNX pack: creates its vault folder, then downloads every
    /// catalogue file from the pack's Hugging Face repo on a background thread
    /// (verified size + SHA-256 before a file lands). Progress and completion
    /// drive the one `ModelPackState` machine through a poll loop, so the
    /// inspector button reads Downloading → Installed/Retry with no extra state.
    pub(crate) fn install_model_pack(
        &mut self,
        id: ModelPackId,
        cx: &mut parallax::gpui::Context<Self>,
    ) {
        use everyword_core::{ModelPackEvent, transition_model_pack};
        let ix = pack_index(id);
        let Some(vault) = self.vault.clone() else {
            self.model_packs[ix] = transition_model_pack(
                std::mem::take(&mut self.model_packs[ix]),
                ModelPackEvent::MarkedUnavailable {
                    reason: "No local storage in this build".to_string(),
                },
            );
            self.note("Model packs need a local vault, which this build does not have", cx);
            cx.notify();
            return;
        };
        if matches!(self.model_packs[ix], ModelPackState::Ready) || matches!(self.model_packs[ix], ModelPackState::Downloading { .. }) {
            return;
        }
        let dir = match vault.ensure_model_pack_dir(id) {
            Ok(dir) => dir,
            Err(error) => {
                self.model_packs[ix] = transition_model_pack(
                    std::mem::take(&mut self.model_packs[ix]),
                    ModelPackEvent::DownloadFailed { reason: error.to_string() },
                );
                self.note(format!("Could not create the model folder: {error}"), cx);
                cx.notify();
                return;
            }
        };
        self.model_packs[ix] = transition_model_pack(
            std::mem::take(&mut self.model_packs[ix]),
            ModelPackEvent::DownloadStarted,
        );
        let spec = everyword_core::model_pack_spec(id);
        self.note(format!("Downloading {} ({} MB)…", spec.label, spec.size_mb), cx);
        let (tx, rx) = std::sync::mpsc::channel::<crate::ai::DownloadMsg>();
        std::thread::spawn(move || crate::ai::download_pack(spec, &dir, &tx));
        let rx = rx;
        let task = cx.spawn(async move |this, cx| {
            loop {
                let timer = cx.background_executor().timer(std::time::Duration::from_millis(200));
                timer.await;
                let (pct, finished) = drain_download_msgs(&rx);
                if pct.is_none() && finished.is_none() {
                    continue;
                }
                let done = finished.is_some();
                let _ = this.update(cx, |this, cx| {
                    let event = match &finished {
                        Some(Ok(())) => ModelPackEvent::DownloadSucceeded,
                        Some(Err(reason)) => ModelPackEvent::DownloadFailed { reason: reason.clone() },
                        None => ModelPackEvent::Progress(pct.unwrap_or(0)),
                    };
                    this.model_packs[ix] = transition_model_pack(std::mem::take(&mut this.model_packs[ix]), event);
                    match &finished {
                        Some(Ok(())) => {
                            // Only the finished pack's engine resets; a sibling pack's
                            // download (or loaded session) is untouched.
                            match id {
                                ModelPackId::Grammar => {
                                    this.gec = None;
                                    this.gec_error = None;
                                }
                                ModelPackId::Voice => {
                                    this.tts.phonon = None;
                                    this.tts.phonon_error = None;
                                }
                                ModelPackId::Dictation => {}
                            }
                            this.refresh_diagnostics();
                            this.note(format!("{} installed", everyword_core::model_pack_spec(id).label), cx);
                        }
                        Some(Err(reason)) => this.note(format!("Download failed: {reason}"), cx),
                        None => {}
                    }
                    if done {
                        this.pack_tasks.remove(&id);
                    }
                    cx.notify();
                });
                if done {
                    break;
                }
            }
        });
        self.pack_tasks.insert(id, task);
        cx.notify();
    }

    /// Read aloud: the selection when there is one, else the caret's block. The OS
    /// voice runs in the shell (`OsTts`); an unavailable voice becomes a `Failed`
    /// speech state with the reason shown, never a silent no-op.
    pub(crate) fn toggle_read_aloud(&mut self, cx: &mut parallax::gpui::Context<Self>) {
        use everyword_core::{SpeechEvent, SpeechState, TtsEngine as _};
        use parallax::gpui::AppContext as _;
        if matches!(self.speech_state, SpeechState::Speaking { .. }) {
            self.tts.stop();
            self.speech_state = everyword_core::transition_speech(
                std::mem::take(&mut self.speech_state),
                SpeechEvent::Stopped,
            );
            self.note("Stopped reading aloud", cx);
            cx.notify();
            return;
        }
        let (start, end) = self.ordered_selection();
        let (text, range) = if start < end && start.block_idx == end.block_idx {
            (self.document.extract_doc_range(start, end), (start, end))
        } else {
            let idx = self.sel_head.block_idx;
            let cell = self.sel_head.cell_idx;
            let text = self
                .document
                .blocks
                .get(idx)
                .map_or_else(String::new, |b| b.cell_text(cell));
            let range = (
                everyword_core::DocPos::cell(idx, cell, 0),
                everyword_core::DocPos::cell(idx, cell, text.len()),
            );
            (text, range)
        };
        let (range_start, range_end) = range;
        // Neural voice: load the pack once, then synthesize off the UI thread;
        // playback starts when the WAV lands (stopping meanwhile drops it).
        if !self.tts.has_phonon()
            && let Some(vault) = &self.vault
            && vault.model_pack_ready(ModelPackId::Voice)
        {
            let dir = vault.model_pack_dir(ModelPackId::Voice);
            if !self.tts.ensure_phonon(&dir)
                && let Some(reason) = self.tts.phonon_error()
            {
                self.note(format!("The neural voice could not start ({reason}); using the system voice"), cx);
            }
        }
        if let Some(engine) = self.tts.phonon_arc() && !text.trim().is_empty() {
            self.speech_state = everyword_core::transition_speech(
                std::mem::take(&mut self.speech_state),
                SpeechEvent::SpeakStarted { start: range_start, end: range_end },
            );
            self.note("Generating speech…", cx);
            let text = text.clone();
            self.speech_task = Some(cx.spawn(async move |this, cx| {
                let wav: Result<Vec<u8>, String> = cx.background_spawn(async move { engine.synthesize_wav(&text) }).await;
                let _ = this.update(cx, |this, cx| {
                    if !matches!(this.speech_state, SpeechState::Speaking { .. }) {
                        return;
                    }
                    match wav.and_then(|bytes| this.tts.write_and_play(&bytes).map_err(|e| e.to_string())) {
                        Ok(_) => this.note("Reading aloud…", cx),
                        Err(reason) => {
                            this.speech_state = everyword_core::transition_speech(
                                std::mem::take(&mut this.speech_state),
                                SpeechEvent::Failed { reason: reason.clone() },
                            );
                            this.note(reason, cx);
                        }
                    }
                    cx.notify();
                });
            }));
            cx.notify();
            return;
        }
        match self.tts.speak(&text) {
            Ok(()) => {
                self.speech_state = everyword_core::transition_speech(
                    std::mem::take(&mut self.speech_state),
                    SpeechEvent::SpeakStarted {
                        start: range_start,
                        end: range_end,
                    },
                );
                self.note(
                    if text.is_empty() {
                        "Nothing to read aloud here"
                    } else {
                        "Reading aloud…"
                    },
                    cx,
                );
            }
            Err(error) => {
                let reason = error.to_string();
                self.speech_state = everyword_core::transition_speech(
                    std::mem::take(&mut self.speech_state),
                    SpeechEvent::Failed {
                        reason: reason.clone(),
                    },
                );
                self.note(reason, cx);
            }
        }
        cx.notify();
    }

    /// Inserts a finished dictation transcript at the caret through the single
    /// mutation path, like a one-click diagnostic fix; returns the new caret.
    fn insert_dictation_text(&mut self, text: &str, cx: &mut parallax::gpui::Context<Self>) -> Option<everyword_core::DocPos> {
        use everyword_core::DocPos;
        let pos = self.sel_head;
        self.edit(everyword_core::EditGroup::Discrete, cx, |doc| {
            let block = doc.blocks.get(pos.block_idx)?;
            let id = block.id;
            let offset = match &block.kind {
                everyword_core::BlockKind::Table(_) => doc.replace_table_cell_range(id, pos.cell_idx, pos.offset..pos.offset, text),
                _ => doc.replace_range(id, pos.offset..pos.offset, text),
            }
            .ok()?;
            Some(DocPos::cell(pos.block_idx, pos.cell_idx, offset))
        })
    }

    /// Dictation on/off. With the offline pack, stopping transcribes the
    /// recording on a background thread and inserts the text at the caret;
    /// without a recognizer this lands in `Failed` with the adapter's reason.
    /// Every transition still runs through the one speech machine.
    pub(crate) fn toggle_dictation(&mut self, window: &mut Window, cx: &mut parallax::gpui::Context<Self>) {
        use everyword_core::{SpeechEvent, SpeechState, SttEngine as _};
        use parallax::gpui::AppContext as _;
        if matches!(self.speech_state, SpeechState::Listening { .. }) {
            self.stt.stop();
            if let Some(text) = self.stt.take_transcript().filter(|t| !t.trim().is_empty()) {
                if let Some(caret) = self.insert_dictation_text(text.trim(), cx) {
                    self.set_caret(caret, window, cx);
                }
                self.speech_state = everyword_core::transition_speech(
                    std::mem::take(&mut self.speech_state),
                    SpeechEvent::HeardFinal,
                );
                self.note("Dictation inserted", cx);
                cx.notify();
                return;
            }
            if let (Some(engine), Some(samples)) = (self.stt.moonshine_arc(), self.stt.take_samples()) {
                self.note("Transcribing…", cx);
                self.speech_task = Some(cx.spawn(async move |this, cx| {
                    let transcript: Result<String, String> = cx.background_spawn(async move { engine.transcribe(&samples) }).await;
                    let _ = this.update(cx, |this, cx| {
                        if !matches!(this.speech_state, SpeechState::Listening { .. }) {
                            return;
                        }
                        match &transcript {
                            Ok(text) if !text.trim().is_empty() => {
                                if let Some(caret) = this.insert_dictation_text(text.trim(), cx) {
                                    this.sel_anchor = caret;
                                    this.sel_head = caret;
                                    this.pending_format = None;
                                    this.preferred_x = None;
                                    this.marked_range = None;
                                    this.caret_reveal = crate::CaretReveal::Pending;
                                }
                                this.speech_state = everyword_core::transition_speech(
                                    std::mem::take(&mut this.speech_state),
                                    SpeechEvent::HeardFinal,
                                );
                                this.note(format!("“{}”", text.trim()), cx);
                            }
                            Ok(_) => {
                                this.speech_state = everyword_core::transition_speech(
                                    std::mem::take(&mut this.speech_state),
                                    SpeechEvent::HeardFinal,
                                );
                                this.note("Nothing was heard", cx);
                            }
                            Err(reason) => {
                                this.speech_state = everyword_core::transition_speech(
                                    std::mem::take(&mut this.speech_state),
                                    SpeechEvent::Failed { reason: reason.clone() },
                                );
                                this.note(reason.clone(), cx);
                            }
                        }
                        cx.notify();
                    });
                }));
                cx.notify();
                return;
            }
            self.speech_state = everyword_core::transition_speech(
                std::mem::take(&mut self.speech_state),
                SpeechEvent::Stopped,
            );
            self.note("Dictation stopped", cx);
            cx.notify();
            return;
        }
        if !self.stt.has_moonshine()
            && let Some(vault) = &self.vault
            && vault.model_pack_ready(ModelPackId::Dictation)
        {
            let dir = vault.model_pack_dir(ModelPackId::Dictation);
            if !self.stt.ensure_moonshine(&dir)
                && let Some(reason) = self.stt.moonshine_error()
            {
                self.note(format!("Offline dictation could not start: {reason}"), cx);
            }
        }
        match self.stt.start_listening() {
            Ok(()) => {
                self.speech_state = everyword_core::transition_speech(
                    std::mem::take(&mut self.speech_state),
                    SpeechEvent::ListenStarted,
                );
                self.note("Listening…", cx);
            }
            Err(error) => {
                let reason = error.to_string();
                self.speech_state = everyword_core::transition_speech(
                    std::mem::take(&mut self.speech_state),
                    SpeechEvent::Failed {
                        reason: reason.clone(),
                    },
                );
                self.note(reason, cx);
            }
        }
        cx.notify();
    }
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
        for engine in [AppGrammarEngine::Native, AppGrammarEngine::Onnx { engine: None, user_words: Vec::new() }] {
            assert!(engine.check_document(&doc).is_empty(), "{:?} checks nothing until its engine/pack is linked", engine.kind());
        }
    }

    #[test]
    fn pack_states_read_the_vault() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        assert!(pack_states(Some(&vault)).iter().all(|s| *s == ModelPackState::NotInstalled));
        for file in everyword_core::model_pack_spec(ModelPackId::Grammar).files {
            let path = vault.model_pack_path(ModelPackId::Grammar, file.path);
            std::fs::create_dir_all(path.parent().ok_or("pack dir")?)?;
            std::fs::File::create(&path)?.set_len(file.size)?;
        }
        let states = pack_states(Some(&vault));
        assert_eq!(states[0], ModelPackState::Ready);
        assert!(matches!(pack_states(None)[0], ModelPackState::Unavailable { .. }), "web holds no packs");
        assert_eq!(
            transition_model_pack(states[0].clone(), ModelPackEvent::Removed),
            ModelPackState::NotInstalled
        );
        Ok(())
    }

    #[test]
    fn two_downloads_drain_independently_to_their_own_outcome() {
        use everyword_core::{ModelPackEvent, transition_model_pack};
        // Two packs downloading at once (the old single poll slot orphaned the first):
        // each channel drains separately and each pack reaches its own terminal state.
        let (tx_g, rx_g) = std::sync::mpsc::channel::<crate::ai::DownloadMsg>();
        let (tx_v, rx_v) = std::sync::mpsc::channel::<crate::ai::DownloadMsg>();
        let mut states = [ModelPackState::Downloading { pct: 0 }, ModelPackState::Downloading { pct: 0 }, ModelPackState::NotInstalled];
        let apply = |states: &mut [ModelPackState; 3], id: ModelPackId, pct: Option<u8>, finished: &Option<Result<(), String>>| {
            let ix = pack_index(id);
            let event = match finished {
                Some(Ok(())) => ModelPackEvent::DownloadSucceeded,
                Some(Err(reason)) => ModelPackEvent::DownloadFailed { reason: reason.clone() },
                None => ModelPackEvent::Progress(pct.unwrap_or(0)),
            };
            states[ix] = transition_model_pack(std::mem::take(&mut states[ix]), event);
        };
        let _ = tx_g.send(crate::ai::DownloadMsg::Progress(40));
        let _ = tx_v.send(crate::ai::DownloadMsg::Progress(70));
        let _ = tx_g.send(crate::ai::DownloadMsg::Progress(90));
        let (pct, fin) = drain_download_msgs(&rx_g);
        apply(&mut states, ModelPackId::Grammar, pct, &fin);
        let (pct, fin) = drain_download_msgs(&rx_v);
        apply(&mut states, ModelPackId::Voice, pct, &fin);
        assert_eq!(states[0], ModelPackState::Downloading { pct: 90 });
        assert_eq!(states[1], ModelPackState::Downloading { pct: 70 });
        let _ = tx_v.send(crate::ai::DownloadMsg::Done(Err("offline".to_string())));
        let _ = tx_g.send(crate::ai::DownloadMsg::Done(Ok(())));
        let (pct, fin) = drain_download_msgs(&rx_g);
        apply(&mut states, ModelPackId::Grammar, pct, &fin);
        let (pct, fin) = drain_download_msgs(&rx_v);
        apply(&mut states, ModelPackId::Voice, pct, &fin);
        assert_eq!(states[0], ModelPackState::Ready);
        assert_eq!(states[1], ModelPackState::Failed { reason: "offline".to_string() });
    }

    #[test]
    fn speech_adapters_report_availability_without_panicking() {
        let mut tts = OsTts::default();
        assert_eq!(tts.speak("   "), Ok(()), "empty text is a no-op everywhere");
        assert!(!tts.is_speaking());
        tts.stop();
        let mut stt = OsStt::default();
        assert!(matches!(stt.start_listening(), Err(LanguageError::Unavailable(_))));
        assert!(!stt.is_listening());
        stt.stop();
    }
}
