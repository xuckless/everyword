<p align="center"><img src="assets/brand/wordmark.svg" alt="everyword" height="48"></p>
<p align="center"><img src="https://img.shields.io/badge/rust-2024-000000?logo=rust&logoColor=white" alt="Rust 2024"> <a href="https://github.com/xuckless/parallax"><img src="https://img.shields.io/badge/parallax-0.9-7656FA" alt="Built with Parallax 0.9"></a> <a href="https://xuckless.github.io/everyword/"><img src="https://img.shields.io/badge/web%20editor-live-5ED6A2" alt="Web Editor"></a> <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-2CCCEB" alt="Apache-2.0"></a></p>

<p align="center"><img src="assets/brand/hero-animated.svg" alt="everyword: a simple, powerful word processor" width="100%"></p>

**A simple, powerful word processor in Rust.** Built with [`xuckless/parallax`](https://github.com/xuckless/parallax) (GPUI), `everyword` is for people who love the calm, paginated clarity of Apple Pages and the speed of a native app, without invisible formatting ghosts or cloud lock-in.

## Why it feels different

Most word processors treat a document like a fragile pile of rich text. Nudge an image by a millimeter and three pages scatter. Paste a sentence from the web and a hidden font follows you for the rest of the chapter.

`everyword` takes a stricter, calmer approach:

1. **Every piece of the page knows what it is.** Headings, paragraphs, code blocks, tables, checklists, equations, dividers, tables of contents and figures are distinct, typed blocks. Styles live in one place, not scattered across invisible runs.
2. **Your styles do the repetitive work.** Set a flow rule once—hit `Enter` after `Question` and you land straight in `Answer`. Counters (`Q1.`, `Step 1:`) renumber themselves as you move sections around, and custom Style Sets travel across documents in your vault.
3. **Images ask before they wreck a page.** Before a figure lands on the sheet, `everyword` checks if it actually fits the remaining space. If it doesn't, a staging sheet lets you crop, shrink to fit, or send it cleanly to the next page.
4. **Close the laptop whenever you want.** Every edit writes to a local vault with atomic saves and a crash-recovery journal. Reopen the app next week and your document, version snapshots, and undo history are right where you left them.

## What's inside

- **Calm glass chrome, real paper.** Docked top bar, left Outline/Pages navigator, right Format and Document inspector, light and dark modes that follow your OS, and 3-column headers and footers (`{page}`, `{total}`, `{title}`).
- **Pages that don't shift under you.** Pagination depends only on your document and zoom level, never on how wide your window happens to be. Widow/orphan rules, keep-with-next, and a live Table of Contents update as you write.
- **Built-in blocks, not bolted-on plugins.** Syntax-highlighted code blocks (10+ languages), multi-line tables, checklists, callout bars, centered math blocks, hyperlinks (`Cmd/Ctrl+click`), and rich copy/paste for styles, TSV tables, and clipboard images.
- **Private writing assistance.** Inline spell and grammar squiggles, one-click fixes, a personal dictionary, read-aloud, and dictation. On macOS and Windows it uses the OS engines first (0 MB extra); on Linux or offline you can pull compact INT8 ONNX packs (~348 MB total) right into the vault.
- **Plays well with everyone else.** Import and export `.docx` (Word and Google Docs), paginated `.pdf`, `.html`, `.md`, and plain text, plus best-effort `.pages` text extraction.
- **Pure core, tested like a compiler.** Document edits, style resolution, pagination math, and file interop live in `everyword-core` with zero UI or disk I/O, checked by randomized edit invariants and headless layout/overlap tests.

| | | | |
|---|---|---|---|
| <img src="assets/brand/icon-pages.svg" width="48" alt=""><br>**Real pages**<br>3-col headers, live ToC | <img src="assets/brand/icon-styles.svg" width="48" alt=""><br>**Living styles**<br>flow rules, counters | <img src="assets/brand/icon-media.svg" width="48" alt=""><br>**Calm media**<br>fit check, crop, stage | <img src="assets/brand/icon-vault.svg" width="48" alt=""><br>**Local vault**<br>auto-save, snapshots |
| <img src="assets/brand/icon-writing.svg" width="48" alt=""><br>**Offline AI**<br>native-first + ONNX | <img src="assets/brand/icon-blocks.svg" width="48" alt=""><br>**Rich blocks**<br>code, tables, lists | <img src="assets/brand/icon-interop.svg" width="48" alt=""><br>**Open formats**<br>DOCX, PDF, HTML, MD | <img src="assets/brand/icon-platforms.svg" width="48" alt=""><br>**Everywhere**<br>desktop and web |

## Try it

```sh
# Run on your desktop
cargo run -p everyword-app

# Or build/run with Parallax (generates app icons and splash from crates/everyword-app/parallax.toml)
cargo install cargo-parallax --version "^0.9"
(cd crates/everyword-app && cargo parallax run)   # add macos, linux, windows, web, or android

# Run the checks
cargo clippy --workspace --all-targets
cargo test --workspace
```

### Under the hood

| Crate | What it owns |
|---|---|
| [`everyword-core`](crates/everyword-core) | Pure document model, style engine, flow & numbering, keyboard edits, undo history, search, image-fit math, diagnostics, and DOCX/PDF/HTML/MD interop |
| [`everyword-store`](crates/everyword-store) | Local vault: atomic writes, crash-recovery journal, revision guards, persistent undo log, snapshots, user dictionary, and model-pack storage |
| [`everyword-app`](crates/everyword-app) | Parallax 0.9 UI shell: glass chrome, paginated canvas, Inspector, Find bar, Image Staging, and native OS / `ort` writing-assistance adapters |

## Read more

- [Roadmap](Roadmap.md) — what's shipped (Phases 0–5) and what's next (Phase 6: Comments, Track Changes, Footnotes, PDF → Editing Mode, Apple & Windows AI)
- [AGENTS.md](AGENTS.md) — product pillars, engineering rules, and Parallax 0.9 conventions
- [Parallax 0.9 guide](docs/parallax/README.md) — local reference for widgets, glass, motion, icons, and the CLI

## Status

Active beta (`0.1.0`) — **179 tests passing**, zero clippy warnings, Phases 0–5 complete. macOS and Windows native speech/spell adapters cross-compile clean and are getting real-hardware smoke tests; see [Roadmap](Roadmap.md) for the road to 1.0.

Copyright 2026 Syed Ali (xuckless). Code under Apache 2.0. The brand in `assets/brand/` is the owner's own and is not covered by that licence.
