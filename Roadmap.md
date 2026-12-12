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
- [x] Header/footer fields `{page}`, `{total}`, `{title}`.
- [x] Table cells that wrap text onto several lines (rows grow to their tallest cell; Up/Down walk a cell's lines).
- [x] Light appearance: the chrome follows the OS light/dark setting via a per-appearance `Palette` row (`Theme::sync_system_appearance` + the `ChromeAppearance` global); `EVERYWORD_APPEARANCE=light|dark` forces one for capture/testing.

## Phase 2 — Custom Style Studio & Templates
- [x] Full Apple Pages-style right Inspector for editing any preset or custom style live (typography, spacing, numbering, borders, accent bars, next-block flow).
- [x] "Create Style from Selection" & live style application workflows.
- [x] Global **Style Sets** and **Document Templates** stored in the local vault (*Assignment Q&A*, *Technical Spec*, *Essay*, *Meeting Notes*).
- [x] Live auto-numbering recomputation across sections (including scoped/resetting counters under `Heading 1`).

## Phase 3 — Local-First Vault & Persistent Memory
- [x] Debounced auto-save with atomic writes (synced temp file renamed over the document); the latest committed document reopens on launch.
- [ ] Crash-recovery journal for edits made inside the auto-save debounce window.
- [ ] Persistent undo/redo log that survives closing and reopening `everyword`.
- [ ] Named snapshots & visual version history timeline per document.
- [ ] Vault document browser (search, tags, recent documents, folders).
- [x] Single-file `.ewd.json` export and open-a-copy import (images are drawn figures today; a bundle with image assets comes with real image import).

## Phase 4 — In-House Rich Blocks & Predictable Media
- [x] **Code Block** (in-house): language tag, monospace theme, line numbers, syntax highlighting, Tab inserts spaces, paste keeps one block.
- [ ] Code block copy button and per-language highlighting beyond the shared keyword table.
- [x] **Predictable Image Placement**: Image Staging & Sizing panel (resize, lock aspect ratio, alignment, caption) with an explicit `NotEnoughSpace` warning and "Shrink to fit".
- [ ] Image staging: crop, "Move to next page", and importing real image files (figures are built-in vector drawings today).
- [x] Tables (header row, Tab traversal, add/remove rows and columns) and callout boxes.
- [ ] Checklists and math/equation blocks (built in-house as typed `BlockKind` variants).

## Phase 5 — Interoperability (Word, Google Docs, PDF, Apple Pages) & Polish
- [x] Plain text, Markdown, and HTML (web page) export from **File ▸ Export**.
- [ ] **PDF**: High-fidelity paginated PDF / Print export (matching 3-column headers/footers) and importing text-based PDFs into structured blocks (skipping OCR for now).
- **Inlays decision (0.9 audit):** the page area stays a GPUI canvas — there is no editable-text inlay kind, an inlay's pixels cannot be blurred by our docked glass (the canvas runs under it everywhere), Linux inlays need Wayland (X11 keeps the placeholder), and controls inlays are our own widgets on Linux anyway. The one earned inlay is `PdfView` (`parallax-inlay-pdf`) when PDF import/export lands: a read-only source preview beside the typed document. A `WebView` inlay for HTML-export preview is deferred until in-app preview is a requirement (open-in-browser via `parallax-system` covers it meanwhile).
- [ ] **Microsoft Word (`.docx`)**: Import and export `.docx` preserving styles, headings, headers/footers, code blocks, and images.
- [ ] **Google Docs**: Interoperability for opening and exporting Google Docs documents (via Google Docs `.docx`/HTML format and optional Drive sync/import workflow).
- [ ] **Apple Pages (`.pages`)**: Investigate and support opening `.pages` bundles (extracting text, styles, headers/footers, and embedded media from Apple's IWA/Index format).
- [ ] Best-effort **Web** target via `cargo parallax run web` (embedded fonts + browser storage adapter).
- [ ] Revisit a formal plugin API only once in-house block architecture has stabilized.
