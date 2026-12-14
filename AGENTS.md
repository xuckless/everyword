# AGENTS.md — everyword

`everyword` is a strictly-typed, local-first document editor built in Rust with [`xuckless/parallax`](https://github.com/xuckless/parallax) (GPUI). It aims to rival **Apple Pages** and **Google Docs** in craft and clarity while being more structured, customizable, and predictable.

---

## 1. Product Pillars (Non-Negotiable)

1. **Apple Pages-inspired chrome & page ergonomics**
   - Docked glass chrome: a top bar, a left Navigator (Pages / Outline) and a right Inspector: **Format** (tabs Style / Layout / More) and **Document** (paper, margins, header/footer fields, templates). The canvas runs under all three and Fit zooms the page into the space between them; a floating HUD, selection bar and figure sheet sit over it.
   - Paginated Word Processing view with **3-column headers and footers** (Left, Center, Right) on top and bottom of every page.
2. **Strictly typed document & style system**
   - No untyped rich-text soup. Every block has an explicit `BlockKind` and `StyleId`.
   - Preset styles (`Title`, `Heading 1`, `Heading 2`, `Heading 3`, `Body`, `Quote`, `Code`) plus full user-editable and user-created styles.
   - Custom styles are data-driven and support:
     - **Next-block flow rules** (e.g., pressing Enter after `Question` automatically starts an `Answer` block).
     - **Auto-numbering & prefixes** (e.g., `Q1.`, `Q2.`, `Step 1:`).
     - **Block decorations** (borders, callout backgrounds, left accent bars, padding).
     - **Reusable Style Sets & Templates** persisted across documents in the local vault.
3. **In-house rich blocks (no premature plugin framework)**
   - Features like **Code Blocks** (language tag, monospace styling, syntax highlighting) are built directly in-house as first-class `BlockKind` variants.
   - Do **not** build a generic dynamic plugin loader until core editing is mature.
4. **Auto-save & persistent memory (local-first vault)**
   - Every edit is persisted automatically; no "Save" panic.
   - Persistent undo/redo history and snapshots survive app restarts (goal; undo history is in-memory today — see `Roadmap.md`).
   - Global user style library and templates live alongside documents in the local vault, with single-file export.
5. **Predictable image placement (no "two continents colliding")**
   - Images never silently explode page layout or teleport text across pages.
   - Every image placement runs an explicit fit check against the available page/column space (`check_image_fit` → `FitOutcome::Fits` vs `FitOutcome::NotEnoughSpace`).
   - If an image does not fit, the editor **loudly reports** insufficient space and/or routes the user through an explicit **Image Staging / Sizing panel** to resize/crop before placing it into the document.

---

## 2. Engineering Rules

### Caveman Code (`.agents/skills/caveman-code/SKILL.md`)
Follow `.agents/skills/caveman-code/SKILL.md` on every change:
1. **Declarative first.** Describe styles, flow transitions, auto-numbering formats, shortcuts, and layout tokens as data (tables, structs, maps) read by small pure engines.
2. **Explicit state.** Every lifecycle (save status, image staging, selection mode, inspector tab) is a single `enum` with named transitions — never scattered booleans.
3. **Simplest implementation** that preserves (1) and (2). No speculative abstractions, no single-use helpers, no duplication, no throwaway tests.
4. **Pure core, thin shell.** Document edits (including keyboard edits in `editing.rs`), style resolution, auto-numbering, search/replace, export rendering, and image-fit math live in `everyword-core` as pure functions with zero UI or filesystem I/O.
5. **One mutation path in the app.** Every document change goes through `EditorShell::edit(group, cx, |doc| ..)`, which records undo only when the document changed (coalescing `EditGroup::Typing`/`Deleting`/`Adjusting` runs), refreshes find matches, and schedules autosave. Never write `self.document` directly or call `history.record` by hand.

### Parallax 0.9 Rules & Design Strategy
- **Read the local Parallax docs first:** The Parallax 0.9 guide lives in `docs/parallax/` (start at `.agents/skills/parallax/SKILL.md`, `docs/parallax/README.md`, `docs/parallax/glass.md`). Reference pages this app relies on (generic widgets, fluid sizing, layout stacks, icons, `parallax-style` transitions and morphs, CSS transforms, the 0.8 migration) are vendored in `docs/parallax/reference/`. The skill's `../../docs/*.md` links point into the Parallax repo: read them at `https://github.com/xuckless/parallax/tree/v0.9.0/docs`.
- **One unified look across all platforms:** `everyword` has one consistent brand look everywhere — do **not** adopt OS-specific looks (`Doors11`, `Donux`, `LaptopLiquid27`). The only exception is calling OS-native dialogs/pickers/functions (file open/save, image pickers, alerts, share) via `parallax-system`.
- **The design is data, ported 1:1:** the look comes from the design export `xuckless/the-wallpaper-project` `src/everyword` (`design.ts`, `parallax.ts`, `ui.tsx`, `everyword.css`). Its tokens live in `theme.rs` (`ChromeColors`, `Grid`, `Veil`, `GlassSpec`, `ShadowSpec`), its curves and durations in `motion.rs`, and its widget vocabulary in `ui.rs`. Change a token there, never at a call site.
- **Build every control from `ui.rs`, including features the design does not draw:** `Btn` (`Kind::{Primary, Well, Ghost}`, `.bar()`, `.icon()`, `.on()`), `Seg` (one choice), `toggles` (joined toggles, any number on: Parallax's connected multi-select `ButtonGroup` in the Seg's track), `select`, `stepper`, `Slider`, `toggle`, `Swatches`, `Tile`, and the layout pieces `row`, `col`/`cols`, `group`, `pair`, `section`, `disclosure` (a section that folds behind a turning chevron, as Pages' inspector does), `empty`, `swap`. They wrap Parallax's widgets, restyled by data in `theme.styles`/`theme.parts` on `Theme::neutral`, or the generic value-in builders. Never hand-roll `div()` chrome or fork an OS look.
  - **Toggles are the generic value-in builders** (`parallax::widgets::generic::Switch` through `ui::toggle`): pass the document's value each render, apply the change in `on_change`, and give each a visible label (it is also the accessible name). Their metrics in `theme.rs` are the design's 34×20 track and 16px knob, with a contrast floor of 1 so the off track is the design's thumb veil (`theme.parts.elastic_switch`).
  - **Selects, steppers and segmented tabs stay on the themed widgets.** The generic `Select` is a two-row floating-label field that does not fit the inspector's label-left rows, the generic `SpinButton` is `i32`-only (font size and line height are fractional), and the generic `Segmented` paints its track in the ring colour.
  - **Icons follow `design.icon`:** ink-2 at rest, ink on hover and when on, ink-3 disabled, never violet. They inherit the text colour, so the rule lives in the button and segmented part-state colours.
  - **A CSS `transition` in the design is a `parallax-style` transition:** `.transition(Props::COLORS, motion::hover())` after the element's other builder calls, on an element with an id. Hover that changes colour is a value from `ui::hovered` (GPUI's `.hover`/`.group_hover` styles apply at paint and never animate). Press feedback is `ui::pressable` (a CSS `scale` that goes down at `--t-press` and back at `--t-open`); stretch and turn with GPUI's CSS transforms (`.scale_x`, `.rotate`), never by resizing. A restart (the save ring) is a new id with a `starting_style`.
  - **Motion comes from `motion.rs`:** `pop_in`/`pop_out` for popovers, the HUD and the selection bar; `panel_in`/`panel_out` for the docked panels; `overlap_in`/`overlap_out` through `ui::swap` for panel and tab switches (a sideways swipe, never a per-row stagger, which left turning panels blank then flashing); `row_in` for rows swiping in together; `move_transition` for layout moves (insets, Fit zoom); `pulse` for the save and landing rings; `arc_bounds` for the figure's flight onto the page; and `rubber` for the inspector seam.
- **Icons:** name icons by role in `icons::IconGlyph`; its table maps each role to a Lucide icon from `parallax::icons` (2,500 names; see `docs/parallax/reference/icons.md`). Never draw icon paths by hand.
- **Chrome owns the pointer over it:** the canvas runs under the docked and floating glass, so every glass container blocks the mouse from it (`.occlude()` on the navigator and inspector, which scroll themselves; `.block_mouse_except_scroll()` on the bar and floating glass, so the wheel still scrolls the canvas). The I-beam belongs to paper alone: `DocumentCanvas` sets it on each page sheet's hitbox, never on the whole canvas.
- **Controls never overlap:** `controls_never_overlap_or_leave_the_window` (tests/visual_headless.rs) checks every control's accessible bounds across panels, floating sheets and window widths. Add a scene to its table for new chrome. Floating glass that would land on other glass moves aside (the selection bar flips below the selection when the bar or the find bar is above it). The smallest pointer target is WCAG 2.5.8's 24px (`Grid::MIN_TARGET`), the stepper's buttons.
- **Inlays (0.9) are reserved, not adopted:** the page canvas stays GPUI (`DocumentCanvas`) — no inlay kind edits typed blocks, and an inlay's pixels cannot be blurred by the docked glass that runs over the canvas. The earned exception is a future `PdfView` inlay for PDF import/export (Phase 5); native controls/web views stay out (brand rule above, Wayland-only on Linux).
- **Glass is the design's shader:** `theme::GLASS_WGSL` blurs the backdrop, saturates it and mixes it with the tint, at the strengths in `GlassSpec`. Docked chrome (bar, navigator, inspector) uses `theme::glass(.., CHROME_GLASS, GlassEdge::..)`; floating chrome (HUD, selection bar, figure sheet, find bar) uses `theme::float_glass`. Both fall back to the spec's solid colour when the shader is unavailable. The window uses client-side decorations and a `Transparent` background, over the design's ground colour.
- **Depend on `parallax` and its plugins (`parallax-system`, `parallax-style`) only** (and, for the web's `start` entry point alone, `wasm-bindgen`: Parallax has no macro for it) — with one earned exception: the writing-assistance AI surface in `crates/everyword-app/src/ai.rs` (`ort` sessions, the Hugging Face pack fetcher via `ureq`+`sha2`, and the `objc2`/`windows` native adapters, all desktop-gated; core stays pure). Never depend directly on `gpui`, `parallax-gpui*`, `parallax-widgets`, `parallax-motion`, or `parallax-platform`. Import GPUI via `parallax::gpui` and common UI types via `parallax::prelude`.
- **Startup:** Call `parallax::widgets::init(cx)` once, then install `everyword_theme(&behaviour, appearance).set(cx)`. The chrome follows the OS light/dark appearance: `everyword_theme(behaviour, appearance)` builds from the appearance's `Palette` row (`theme.rs`), `launch` picks the initial appearance from `cx.window_appearance()`, and each window keeps it in step via `Theme::sync_system_appearance` plus the `ChromeAppearance` global raw chrome reads. Never hard-code raw UI chrome colors outside `ChromeColors` tokens. (Document content colors come from `StyleDef` data.)
- **Overlays:** Wrap the root window view in `Root` when using popovers, menus, dialogs, or sheets.
- **Accessibility:** Give interactive controls `.accessibility_label(..)` and custom elements an id + `.role(..)`.
- **Run with the CLI:** `cargo run -p everyword-app` (or `(cd crates/everyword-app && cargo parallax run)` with `cargo-parallax ^0.9`; config lives in `crates/everyword-app/parallax.toml`).
- **Platform focus:** Desktop is primary; keep `everyword-core` platform-agnostic so Web remains viable via Parallax without extra complexity. `lib.rs` has every entry point: `main.rs` (desktop), `android_main!` and the web's `start`, which embeds `fonts/` (a browser has no system fonts; add a font there and to `WEB_FONTS` before drawing with it). The web has no filesystem, so no vault (`Vault::default_root()` is `None`). `cargo parallax run web --open` / `run android`.
- **Windows open asynchronously (since 0.7):** `cx.open_window(..)` returns a task; detach it with `.detach_and_log_err(cx)` and configure the new editor inside the open closure (see `open_document_window`'s `setup`). Tests that open windows through app code run `run_until_parked()` before reading them.
- **Layout inspector (debug builds):** Ctrl+Shift+I (Cmd+Shift+I on macOS) opens Parallax's layout inspector over any window wrapped in `Root`: padding, gaps, baselines, overflow, small tap targets and low contrast. Use it before guessing at a layout bug; keep the shortcut free.
- **Caret and scroll reveal:** to scroll something into view from prepaint, call `window.request_autoscroll(bounds)`; the canvas uses it for the caret.

### Rust & Error Handling
- Edition 2024, Cargo resolver 3.
- Workspace clippy lints deny `unwrap_used`, `panic`, `todo`, and `dbg_macro` (and warn on `expect_used`). Use typed `thiserror` error enums (`CoreError`, `VaultError`) in library crates.
- Tests must be durable, behavioral, and table-driven where multiple cases share an assertion shape.

### Git & Commits
- Commit incrementally as each coherent unit of work passes `cargo clippy --workspace --all-targets` and `cargo test --workspace`.
- Keep commits small, focused, and descriptive.

---

## 3. Workspace Layout

```text
everyword/
├── AGENTS.md                   # This file
├── Roadmap.md                  # Phased product & engineering roadmap
├── Cargo.toml                  # Workspace manifest & shared lints/dependencies
└── crates/
    ├── everyword-core/         # Pure domain model: Document, 3-col HeaderFooter, Styles, Flow, keyboard edits, undo history, search, export, Image fit
    ├── everyword-store/        # Local-first vault: auto-save state machine, atomic writes, global style library, JSON/file I/O
    └── everyword-app/          # Parallax 0.8 UI shell (toolbar, paginated canvas, inspector, find bar, image staging)
```

### Dependency Direction
```text
everyword-app ──▶ everyword-store ──▶ everyword-core
              └──▶ parallax (0.9) + parallax-style, parallax-system
```
`everyword-core` must **never** depend on `parallax` or perform filesystem I/O.

---

## 4. Common Commands

```bash
# Run all tests: core + store unit tests and the app's headless GPUI behaviour/layout tests
cargo test --workspace

# Typecheck and lint everything
cargo clippy --workspace --all-targets

# Run the desktop app (from workspace root, or via Parallax CLI inside crates/everyword-app)
cargo run -p everyword-app
# or (requires cargo-parallax ^0.8):
(cd crates/everyword-app && cargo parallax run)

# Render real GPU screenshots of the app scenes (default, rich, multipage, staging, find, more) in an
# off-screen compositor (needs mutter, xprop, ImageMagick); PNGs land in target/visual-tests/
scripts/visual_capture.sh
```
