# AGENTS.md — everyword

`everyword` is a strictly-typed, local-first document editor built in Rust with [`xuckless/parallax`](https://github.com/xuckless/parallax) (GPUI). It aims to rival **Apple Pages** and **Google Docs** in craft and clarity while being more structured, customizable, and predictable.

---

## 1. Product Pillars (Non-Negotiable)

1. **Apple Pages-inspired chrome & page ergonomics**
   - Clean, focused floating toolbar + collapsible right-side Inspector: **Format** (tabs Style / Layout / More) and **Document** (paper, margins, header/footer fields, templates).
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

### Parallax 0.7 Rules & Design Strategy
- **Read the local Parallax docs first:** The Parallax 0.7 guide lives in `docs/parallax/` (start at `.agents/skills/parallax/SKILL.md`, `docs/parallax/README.md`, `docs/parallax/glass.md`). Reference pages this app relies on (generic widgets, fluid sizing, layout stacks, icons, the 0.7 migration) are vendored in `docs/parallax/reference/`. The skill's `../../docs/*.md` links point into the Parallax repo: read them at `https://github.com/xuckless/parallax/tree/v0.7.0/docs`.
- **One unified look across all platforms:** `everyword` has one consistent brand look everywhere — do **not** adopt OS-specific looks (`Doors11`, `Donux`, `LaptopLiquid27`). The only exception is calling OS-native dialogs/pickers/functions (file open/save, image pickers, alerts, share) via `parallax-native-ui`.
- **Generic widgets transformed by data:** Build from Parallax's widgets restyled by data, never hand-rolled `div()` chrome or OS-look forks:
  - **Toggles are the generic value-in builders** (`parallax::widgets::generic::{Switch, Checkbox}`): pass the document's value each render, apply the change in `on_change`, and give each a visible `.label(..)` (it is also the accessible name). Their sizes derive in `theme.rs` from Parallax's bases with `Grid::CONTROL_H` as the touch target (`theme.parts.elastic_switch` / `elastic_checkbox`).
  - **Selects, spin buttons, segmented tabs and the colour picker stay on the themed widgets** (`Theme::neutral` restyled in `theme.styles`/`theme.parts`). The generic `Select` is a two-row floating-label field that does not fit the inspector's 32px label-left rows, the generic `SpinButton` is `i32`-only (font size and line height are fractional), the generic `Segmented` paints its track in the ring colour on our dark chrome, and the colour picker has no generic binding yet.
  - **Colour roles meet WCAG non-text contrast:** the generic widgets pick the first colour role with 3:1 on `colors.surface` (`secondary`, `input`, `ring`, `muted_foreground`). `colors.input` is `ChromeColors::CONTROL_EDGE` for that reason; keep it at 3:1 when retuning the chrome.
- **Icons:** name icons by role in `icons::IconGlyph`; its table maps each role to a Lucide icon from `parallax::icons` (2,500 names; see `docs/parallax/reference/icons.md`). Never draw icon paths by hand.
- **Frosted glass everywhere:** Every floating chrome container (toolbar, inspector drawer, bottom bar, find bar, staging panel) uses `theme::apply_frost_glass` (Parallax frosted backdrop with a solid `ChromeColors` fallback). The window uses client-side decorations and a `Transparent` background; the app paints its own stage backdrop (`apply_stage_backdrop`) behind the floating chrome.
- **Depend on `parallax` (and `parallax-native-ui` when needed) only.** Never depend directly on `gpui`, `parallax-gpui*`, `parallax-widgets`, `parallax-motion`, or `parallax-platform`. Import GPUI via `parallax::gpui` and common UI types via `parallax::prelude`.
- **Startup:** Call `parallax::widgets::init(cx)` once, then install `everyword_theme(&behaviour).set(cx)`. The chrome theme is dark-only today; a light appearance synced via `Theme::sync_system_appearance` is a Roadmap item. Never hard-code raw UI chrome colors outside `ChromeColors` tokens. (Document content colors come from `StyleDef` data.)
- **Overlays:** Wrap the root window view in `Root` when using popovers, menus, dialogs, or sheets.
- **Accessibility:** Give interactive controls `.accessibility_label(..)` and custom elements an id + `.role(..)`.
- **Run with the CLI:** `cargo run -p everyword-app` (or `(cd crates/everyword-app && cargo parallax run)` with `cargo-parallax ^0.7`; config lives in `crates/everyword-app/parallax.toml`).
- **Platform focus:** Desktop is primary; keep `everyword-core` platform-agnostic so Web remains viable via Parallax without extra complexity.
- **Windows open asynchronously (0.7):** `cx.open_window(..)` returns a task; detach it with `.detach_and_log_err(cx)` and configure the new editor inside the open closure (see `open_document_window`'s `setup`). Tests that open windows through app code run `run_until_parked()` before reading them.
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
    └── everyword-app/          # Parallax 0.7 UI shell (toolbar, paginated canvas, inspector, find bar, image staging)
```

### Dependency Direction
```text
everyword-app ──▶ everyword-store ──▶ everyword-core
              └──▶ parallax (0.7)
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
# or (requires cargo-parallax ^0.7):
(cd crates/everyword-app && cargo parallax run)

# Render real GPU screenshots of the app scenes (default, rich, multipage, staging, find, more) in an
# off-screen compositor (needs mutter, xprop, ImageMagick); PNGs land in target/visual-tests/
scripts/visual_capture.sh
```
