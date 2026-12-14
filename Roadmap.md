# everyword — Roadmap

A strictly-typed, local-first document editor built with Rust and `xuckless/parallax`, inspired by **Apple Pages** and **Google Docs**.

---

## Phase 0 — Foundation & Architecture
- [x] Establish `AGENTS.md`, `Roadmap.md`, and Cargo workspace (`everyword-core`, `everyword-store`, `everyword-app`).
- [x] Strictly-typed `Document` model with `PageSetup`, 3-column `HeaderFooter` (left / center / right), `Block` (`Paragraph`, `Code`, `Table`, `Image`, `Divider`), and typed inline spans.
- [x] Declarative `StyleDef` & `StyleSet` system with built-in presets (`Title`, `Heading 1–3`, `Body`, `Quote`, `Code`) plus custom style rules:
  - Next-block flow rules (e.g., Enter after `Question` → `Answer`).
  - Auto-numbering & prefixes (e.g., `Q1.`, `Q2.`).
  - Block decorations (borders, callout backgrounds, left accent bars).
- [x] Explicit image-fit validation (`check_image_fit`) that refuses silent layout explosions.
- [x] Local-first vault foundation (`SaveState` machine + JSON persistence) and runnable Parallax desktop shell showing the Apple Pages-inspired 3-column header/footer page canvas and style inspector.

## Phase 1 — Core Editing & Typography
- [x] Interactive wrapped multi-line block editing (caret, selection, copy/paste, IME, Enter split/flow, Shift+Enter soft break, Backspace merge at column 0, Up/Down cross-block navigation, Undo/Redo).
- [x] Inline formatting toggles & shortcuts (`Ctrl/Cmd+B/I/U`, Strikethrough, Inline Code) + formatting toolbar strip and live word/character counter.
- [x] Keyboard-driven style switching (`Ctrl/Cmd+Alt+1..3` for Headings, `Ctrl/Cmd+Alt+0` for Body) and automatic `Enter` flow transitions (`Question` → `Answer`).
- [x] Live 3-column header & footer editing (Left, Center, Right).
- [x] Sub-span rich text rendering (custom `DocumentCanvas` element + `EntityInputHandler`: mixed bold, italic, underline, strikethrough, highlight, and inline code inside a single wrapped paragraph).
- [x] Multi-page pagination engine (manual page breaks, keep-with-next, widow/orphan control) with caret auto-scroll.
- [x] Typing-run undo coalescing (one undo step per typed or deleted run; no-op edits add none).
- [x] Find & Replace (`Ctrl/Cmd+F`): match case, whole words, highlighted matches, Replace / Replace All.
- [x] Rich clipboard: same-session copy/paste preserves fonts, colours, styles, tables, code and checklists; TSV pasted into a table fills cells across/down; clipboard images and copied files paste as fitted figures; pasted URLs autoformat into hyperlinks (model, Cmd/Ctrl+click, context-menu link actions, Markdown/HTML/DOCX round-trip).
- [x] Window-invariant pagination: layout depends only on the document and zoom scale — identical page/row structure at desktop, phone and 100x100 windows and at 100%/50%/25%/13% scales (headless-verified); oversized figures, captions, unbreakable tokens and long code lines never leave the sheet.
- [x] Header/footer fields `{page}`, `{total}`, `{title}`.
- [x] Table cells that wrap text onto several lines (rows grow to their tallest cell; Up/Down walk a cell's lines).
- [x] Light appearance: the chrome follows the OS light/dark setting via a per-appearance `Palette` row (`Theme::sync_system_appearance` + the `ChromeAppearance` global); `EVERYWORD_APPEARANCE=light|dark` forces one for capture/testing.

## Phase 2 — Custom Style Studio & Templates
- [x] Full Apple Pages-style right Inspector for editing any preset or custom style live (typography, spacing, numbering, borders, accent bars, next-block flow).
- [x] Page setup in the Document panel: US Letter/A4 in portrait or landscape, with per-document top/bottom/side margins.
- [x] "Create Style from Selection" & live style application workflows.
- [x] Global **Style Sets** and **Document Templates** stored in the local vault (*Assignment Q&A*, *Technical Spec*, *Essay*, *Meeting Notes*).
- [x] Live auto-numbering recomputation across sections (including scoped/resetting counters under `Heading 1`).
- [x] Generated **table of contents** (`Contents` bar button): outline levels on styles (custom heading clones inherit), derived entries with page numbers from a two-pass layout, click-to-jump, inspector depth/page-number options; Markdown/HTML lists and a real DOCX TOC field on export; the Navigator outline reads the same levels.

## Phase 3 — Local-First Vault & Persistent Memory
- [x] Debounced auto-save with atomic writes (synced temp file renamed over the document); the latest committed document reopens on launch.
- [x] Crash-recovery journal for edits made inside the auto-save debounce window (atomic journal write on every edit, cleared by the next good save; a newer journal wins on reopen).
- [x] Persistent undo/redo log that survives closing and reopening `everyword` (serialized `EditHistory` in the vault, saved with each flush).
- [x] Named snapshots & visual version history timeline per document (Document panel ▸ Version history: save/restore, newest first).
- [x] Vault document browser (search over title/id/tags/folder, recent documents) in the Document panel; tags and the folder are stored on the document and editable there, and an already-open document is not opened twice.
- [x] Single-file `.ewd.json` export and open-a-copy import (images are drawn figures today; a bundle with image assets comes with real image import).

## Phase 4 — In-House Rich Blocks & Predictable Media
- [x] **Code Block** (in-house): language tag, monospace theme, line numbers, syntax highlighting, Tab inserts spaces, paste keeps one block.
- [x] Code block copy button (inspector) and per-language highlighting: a declarative per-language table (rust, python, js/ts, java, c/c++, go, verilog, sql, lua, shell) replaces the shared keyword list.
- [x] **Predictable Image Placement**: Image Staging & Sizing panel (resize, lock aspect ratio, alignment, caption) with an explicit `NotEnoughSpace` warning and "Shrink to fit".
- [x] Image staging: crop (staging sheet disclosure + inspector sliders, fit math uses the cropped size), "Move to next page" (`page_break_before`, set by the staging overflow path or the inspector toggle), and importing real image files (PNG/JPEG/GIF/BMP/WebP sniffed and stored on the block). The canvas paints imported pixels clipped to the crop window (the figure well stands in for built-in drawings); DOCX, HTML and Markdown exports carry the bytes.
- [x] Tables (header row, Tab traversal, add/remove rows and columns) and callout boxes.
- [x] Checklists and math/equation blocks as typed `BlockKind` variants (Enter splits/ticks via Ctrl/Cmd+Enter or the inspector; math renders centred).

## Phase 5 — Interoperability (Word, Google Docs, PDF, Apple Pages) & Polish
- [x] Plain text, Markdown, and HTML (web page) export from **File ▸ Export**.
- [x] **PDF**: Paginated PDF export matching 3-column headers/footers (`{page}`/`{total}` resolved per page, manual breaks honoured) and importing text-based PDFs into structured blocks (heading heuristic; skipping OCR for now).
- **Inlays decision (0.9 audit):** the page area stays a GPUI canvas — there is no editable-text inlay kind, an inlay's pixels cannot be blurred by our docked glass (the canvas runs under it everywhere), Linux inlays need Wayland (X11 keeps the placeholder), and controls inlays are our own widgets on Linux anyway. The one earned inlay is `PdfView` (`parallax-inlay-pdf`) when PDF import/export lands: a read-only source preview beside the typed document. A `WebView` inlay for HTML-export preview is deferred until in-app preview is a requirement (open-in-browser via `parallax-system` covers it meanwhile).
- [x] **Microsoft Word (`.docx`)**: Import and export `.docx` preserving styles, headings, headers/footers (PAGE/NUMPAGES fields), lists (real `numbering.xml` markers on import), code blocks, tables, checklists, and embedded images.
- [x] **Google Docs**: Opening/exporting via the `.docx` and web-page (HTML) routes Docs itself offers (HTML import builds typed blocks, including bullet and numbered lists; export via Word/HTML above). Drive sync/import workflow is **not** included: it needs Google OAuth credentials this local-first app does not have.
- [x] **Apple Pages (`.pages`)**: Best-effort text extraction from IWA/protobuf streams (Snappy-framed chunks decoded, readable strings recovered as Body blocks). Styles, headers/footers, and media are not reconstructed — the format is undocumented and version-shifting.
- [x] Best-effort **Web** target via `cargo parallax run web`: the app compiles for `wasm32-unknown-unknown` with embedded fonts; the web has no filesystem, so documents live for the session (export to download) instead of a vault.
- [x] Plugin API revisited (2026-12): **deferred by decision** — in-house typed blocks (code, checklist, math, image) keep proving the core pattern; a formal plugin API stays out until that architecture is stable for a release cycle.
- [x] **Writing assistance, native-first (2026-12), completed end to end:** spell/grammar diagnostics as pure core data (`TextDiagnostic`, `DiagnosticKind`) with inline squiggles on the canvas (red spelling, blue grammar) and one-click fixes + "learn word" in Format ▸ More ▸ Writing. Engines are selected per platform from a declarative matrix (`NATIVE_SUPPORT` in `everyword-core::language`): macOS/Windows default to the OS checker, Linux/web to the 0 MB built-in rule engine (common misspellings, repeated words, `a`/`an`, sentence capitals — unknown words are never flagged), and any platform can switch to a downloadable ONNX pack. `GrammarEngine`/`TtsEngine`/`SttEngine` traits live in core; the app shells (`crates/everyword-app/src/language.rs` routing, `src/ai.rs` model IO) implement every row: Linux read-aloud via speech-dispatcher/espeak, the Web Speech API in the browser, macOS `NSSpellChecker`/`AVSpeechSynthesizer`/`SFSpeechRecognizer` and Windows COM `ISpellChecker`/`SpeechSynthesizer`/`SpeechRecognizer` (both cross-compile clean — `aarch64-apple-darwin`, `x86_64-pc-windows-msvc` — runtime on real Mac/Windows hardware is the one remaining manual check), and all three ONNX packs live behind lazy `ort` sessions: GECToR grammar correction (iterative tagging, word-aligned suggestions), Phonon neural voice (flow+Mimi streaming to WAV, played by the OS player), and Moonshine offline dictation (OS recorder → transcription inserted at the caret). Packs (grammar ~125 MB, voice ~62 MB, dictation ~160 MB) download from Hugging Face into the vault's `models/` area behind the `ModelPackState` lifecycle, each file size- and SHA-256-verified against the core catalogue before it lands; speech runs on one `SpeechState` machine with the speaking range highlighted on the page. The dependency rule bends for exactly this: `ort`/`ureq`/`sha2` (desktop) plus `objc2`/`windows` bindings are the shell's AI surface, nowhere in core.

## Phase 6 — Pages & Docs Parity, PDF Editing & v1.0 Shipping

### Review & Editing Workflow
- [ ] **Comments** (margin annotations anchored to typed block/span ranges, resolve/reopen, `.docx` comment round-trip).
- [ ] **Track Changes / Suggesting mode** (insert/delete/format revisions with accept/reject per change or all, `.docx` revision round-trip).

### Long-Form & Publishing Depth
- [ ] **Footnotes & endnotes** (auto-numbered inline markers, bottom-of-page footnote area / end-of-document endnotes, DOCX/HTML/PDF export).
- [ ] **Section breaks** (different first-page header/footer, mixing portrait & landscape pages, multi-column body sections).
- [ ] **Real math typesetting** (rendered TeX/LaTeX equations instead of centered plain text).
- [ ] **Table depth** (merged/split cells, draggable column widths, cell shading/borders, multi-page table splits with repeating header rows).

### Everyday Muscle Memory & Native AI
- [ ] **Native printing** (`Ctrl/Cmd+P` directly to the OS print dialog).
- [ ] **Horizontal ruler** (draggable margins, first-line/hanging indents, tab stops).
- [ ] **PDF → Editing Mode**:
  - Upgraded digital PDF parser (`ToUnicode` CMaps, font size/weight/italic spans, column/table layout grouping, embedded image extraction).
  - Native-first + compact ONNX OCR fallback (`OcrEngine` trait + `ModelPackId::Ocr`: macOS Vision `VNRecognizeTextRequest`, Windows `Windows.Media.Ocr.OcrEngine`, Linux/fallback PP-OCRv5 mobile ONNX ~20–30 MB; optional heavy layout VLM pack for scanned tables/math).
- [ ] **Apple Writing Tools** (macOS 15.2+): attach `NSWritingToolsCoordinator` + `NSWritingToolsCoordinatorDelegate` (already available in `objc2-app-kit 0.3.2`) to the window's `NSView` for native Proofread, Rewrite, Tone, Summarize, Key Points, List, Table, and Compose over the GPUI canvas (plus optional `FoundationModels` Swift/C bridge on macOS 26+).
- [ ] **Windows AI writing tools** (Copilot+ PCs): capability-probed headless `Microsoft.Windows.AI.Text` (`TextRewriter`, `TextSummarizer`, `TextToTableConverter`, `LanguageModel` / Phi Silica via Windows App SDK + `windows-bindgen`), surfaced in `everyword`'s own selection bar / Inspector with graceful fallback to built-in rules / ONNX grammar pack on non-NPU PCs.

### Scale & Shipping (v1.0)
- [ ] **Asset storage & schema durability**: move embedded image bytes out of monolithic `.ewd.json` into content-addressed vault blobs (for 100+ page image-heavy docs) and add explicit `.ewd.json` schema versioning & migrations.
- [ ] **Distribution & verification**: GitHub Actions CI (`clippy` + `test`), `README.md`, `LICENSE`, signed desktop installers, and real-hardware macOS/Windows smoke tests (including native speech/spell/Writing Tools).
