<p align="center"><img src="assets/brand/wordmark.svg" alt="everyword" height="48"></p>
<p align="center"><img src="https://img.shields.io/badge/rust-2024-000000?logo=rust&logoColor=white" alt="Rust 2024"> <a href="https://github.com/xuckless/parallax"><img src="https://img.shields.io/badge/parallax-0.9-7656FA" alt="Built with Parallax 0.9"></a> <img src="https://img.shields.io/badge/license-Apache--2.0-2CCCEB" alt="Apache-2.0"></p>

<p align="center"><img src="assets/brand/hero-animated.svg" alt="everyword: strictly-typed, local-first document editor" width="100%"></p>

**A strictly-typed, local-first document editor in Rust.** Built with [`xuckless/parallax`](https://github.com/xuckless/parallax) (GPUI), `everyword` pairs Apple Pages-inspired glass chrome and paginated typography with predictable block structure, custom style flows, an auto-saving local vault, and native-first offline writing AI.

## How it works

No untyped rich-text soup and no "move an image one pixel and break twelve pages":

1. **Every block has a type and a style.** Paragraphs, headings, code blocks, tables, checklists, math, dividers, tables of contents and figures are explicit `BlockKind` variants styled by data (`StyleDef` / `StyleSet`).
2. **Styles drive the document.** Press `Enter` after `Question` to flow straight into `Answer`, recompute scoped counters (`Q1.`, `Step 1:`) live, and save reusable Style Sets and Templates in your vault.
3. **Media never breaks layout silently.** Every figure runs an explicit page-budget check (`check_image_fit`) before placement; if it will not fit, the staging sheet lets you scale, crop, shrink to fit, or move it to the next page.
4. **Local-first by default.** Atomic auto-save, a crash-recovery journal, persistent undo/redo across restarts, named snapshots, and native-first writing assistance (OS engines first, compact ONNX packs on demand).

## What you get

- **Paginated canvas & glass chrome.** Docked top bar, left Navigator (Pages / Outline), right Format & Document Inspector, floating HUD and selection bar, light/dark system appearance, and 3-column headers/footers (`{page}`, `{total}`, `{title}`).
- **Window-invariant pagination.** Page breaks, keep-with-next, widow/orphan control, and live two-pass Table of Contents depend only on the document and zoom scale—never the window size.
- **Rich editing & clipboard.** Sub-span bold/italic/underline/strikethrough/highlight/inline code, real hyperlinks (`Cmd/Ctrl+click`, URL autoformat), Find & Replace with full Unicode case folding, and rich copy/paste (styles, tables, TSV grids, clipboard images).
- **In-house rich blocks.** Syntax-highlighted code blocks (10+ declarative language tables), wrapping multi-line tables, checklists, callout decorations, math blocks, and cropped raster figures (PNG/JPEG/GIF/BMP/WebP).
- **Local-first vault.** Debounced atomic writes, crash-recovery journal, persistent undo/redo history, version snapshots, folder/tag browser, and single-file `.ewd.json` export.
- **Native-first writing AI.** Inline spell/grammar squiggles, one-click fixes, user dictionary, read-aloud, and dictation—using macOS (`NSSpellChecker` / `AVSpeechSynthesizer` / `SFSpeechRecognizer`) and Windows (`ISpellChecker` / WinRT Speech) natively, or optional compact INT8 ONNX packs (~348 MB total: GECToR grammar, Phonon 31M voice, Moonshine Streaming dictation) via lazy `ort` sessions.
- **Format interop.** Import and export `.docx` (Word / Google Docs), paginated `.pdf`, `.html`, `.md`, plain text, and best-effort `.pages` text extraction.
- **Pure core, thin shell.** `everyword-core` has zero UI or filesystem I/O and is backed by randomized edit-invariant, headless GPUI behavior, and layout/overlap tests.

| | | | |
|---|---|---|---|
| <img src="assets/brand/icon-pages.svg" width="48" alt=""><br>**Paginated canvas**<br>3-col headers, live ToC | <img src="assets/brand/icon-styles.svg" width="48" alt=""><br>**Typed styles**<br>flow rules, counters | <img src="assets/brand/icon-media.svg" width="48" alt=""><br>**Predictable media**<br>fit check, crop, stage | <img src="assets/brand/icon-vault.svg" width="48" alt=""><br>**Local vault**<br>auto-save, snapshots |
| <img src="assets/brand/icon-writing.svg" width="48" alt=""><br>**Writing AI**<br>native-first + ONNX | <img src="assets/brand/icon-blocks.svg" width="48" alt=""><br>**Rich blocks**<br>code, tables, lists | <img src="assets/brand/icon-interop.svg" width="48" alt=""><br>**Interop**<br>DOCX, PDF, HTML, MD | <img src="assets/brand/icon-platforms.svg" width="48" alt=""><br>**Cross-platform**<br>desktop and web |

## Quick start

```sh
# Run the desktop app
cargo run -p everyword-app

# Or run / bundle with cargo-parallax (uses crates/everyword-app/parallax.toml icons & splash)
cargo install cargo-parallax --version "^0.9"
(cd crates/everyword-app && cargo parallax run)       # desktop; add macos, linux, windows, web, or android

# Verify everything
cargo clippy --workspace --all-targets
cargo test --workspace
```

### Workspace layout

| Crate | Role |
|---|---|
| [`crates/everyword-core`](crates/everyword-core) | Pure domain model: typed `Document`, styles, flow, auto-numbering, keyboard edits, undo history, search, image-fit math, diagnostics, DOCX/PDF/HTML/MD interop |
| [`crates/everyword-store`](crates/everyword-store) | Local-first vault: atomic saves, crash-recovery journal, revision guards, persistent undo log, snapshots, user dictionary, model-pack directories |
| [`crates/everyword-app`](crates/everyword-app) | Parallax 0.9 UI shell: glass chrome, paginated `DocumentCanvas`, Inspector, Find bar, Image Staging, native OS & lazy `ort` AI adapters |

## Docs

- [Roadmap](Roadmap.md) — completed Phases 0–5 and Phase 6 (Pages/Docs parity, PDF → Editing Mode, v1.0)
- [Engineering rules & architecture](AGENTS.md) — product pillars, Caveman Code, Parallax 0.9 rules
- [Local Parallax 0.9 guide](docs/parallax/README.md) — widgets, glass, motion, icons, CLI

## Status

Active beta (`0.1.0`): **179 workspace tests passing**, zero clippy warnings, and all five core phases shipped. macOS and Windows native speech/spell adapters cross-compile clean and are undergoing real-hardware verification; see [Roadmap](Roadmap.md) for Phase 6.

Copyright 2026 Syed Ali (xuckless). Code under Apache 2.0. The brand in `assets/brand/` is the owner's own and is not covered by that licence.
