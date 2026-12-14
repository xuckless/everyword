//! `everyword` application shell: the design of `the-wallpaper-project/src/everyword`, ported 1:1.
//! Docked frosted glass (bar, navigator, inspector) over a desk the paper scrolls under, floating glass
//! for what comes and goes (page counter, selection bar, figure sheet, find bar), and the design's
//! widget vocabulary (`ui.rs`) for every control.

pub mod ai;
pub mod editor;
mod find;
pub mod language;
mod icons;
mod inspector;
mod menus;
pub mod motion;
pub mod theme;
mod ui;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

/// The monotonic clock GPUI's executor reports: `std` time on native targets,
/// `web-time` in the browser (where std time cannot measure).
#[cfg(target_family = "wasm")]
pub(crate) type Instant = web_time::Instant;
#[cfg(not(target_family = "wasm"))]
pub(crate) type Instant = std::time::Instant;

use everyword_core::{
    Block, BlockKind, CharacterStyle, ChecklistBlock, ChecklistItem, CodeBlock, DeleteUnit, DocPos, Document, EditGroup, EditHistory,
    ExportFormat, FindOptions, FitOutcome, FontWeight, FormatFlag, ImageBlock, ImageStagingEvent, ImageStagingState,
    ImageVisualKind, ListKind, MathBlock, ModelPackState, SpaceBudget, SpeechState, StyleDef, StyleId, TableBlock, TemplateKind, TextAlign, TextDiagnostic, TextFormat, TocBlock,
    check_image_fit, next_char_boundary, next_word_boundary, prev_char_boundary,
    prev_word_boundary, sniff_image, transition_image_staging,
};
use everyword_store::{SaveEvent, SaveState, Vault, transition_save_state};
use parallax::gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardEntry, ClipboardItem, Context, Corners, Decorations, Entity,
    EntityInputHandler, FocusHandle, Focusable, Font, FontWeight as GpuiFontWeight, Hsla, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, SharedString, Subscription, TextRun, TitlebarOptions, TouchEvent, TouchPhase,
    UTF16Selection, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowDecorations, WindowOptions, canvas, div, point, prelude::*, px, rgb, size,
};
use parallax::motion::implicit::Phase;
use parallax::motion::{AnimateExt as _, Chain as _, Implicit, ImplicitExt as _, Presence};
use parallax::widgets::text_field::{TextField, TextFieldEvent, TextFieldPart};
use parallax::widgets::{
    Appearance, DropdownMenu, MenuBuilder as _, MenuItem, Root, ScrollView, ScrollbarMode, Scrollbars,
    SelectEvent, SelectItem, SelectState, SpinButtonEvent, SpinButtonState, Theme,
};

use crate::editor::{DocumentCanvas, DocumentLayout, FontCatalog, VisualRowKind, paint_vector_figure, word_range_at};
use crate::find::FindState;
use parallax_style::transition::{Props, TransitionExt as _};
use crate::icons::IconGlyph;
use crate::motion::{
    ARC_MS, PULSE_MS, arc_bounds, move_transition, panel_in, panel_out, pop_in, pop_out, pulse, row_in, rubber,
    timing,
};
use crate::theme::{
    ChromeAppearance, ChromeColors, GlassEdge, Grid, LaunchBehaviour, LayoutMode, Veil, continuous,
    everyword_theme, float_glass, glass, palette, register_shaders,
};
use crate::ui::{Btn, Kind, Seg, anchor, pressable};

parallax::gpui::actions!(
    everyword,
    [
        Undo,
        Redo,
        SaveDocument,
        NewDocument,
        OpenDocumentCopy,
        ExportDocument,
        ExportPdf,
        ExportDocx,
        ImportPdf,
        ImportDocx,
        ImportPages,
        ImportHtml,
        ImportImageFile,
        ExportText,
        ExportMarkdown,
        ExportHtml,
        Find,
        FindNext,
        FindPrevious,
        ShowVault,
        ToggleInspector,
        FullScreen,
        MinimizeWindow,
        ZoomWindow,
        QuitEditor,
        SelectAll,
        CopySelection,
        CutSelection,
        PasteClipboard,
        ToggleBold,
        ToggleItalic,
        ToggleUnderline,
        ToggleStrikethrough,
        ToggleInlineCode,
        ApplyHeading1,
        ApplyHeading2,
        ApplyHeading3,
        ApplyBody,
        EditorUp,
        EditorDown,
        EditorSelectUp,
        EditorSelectDown,
        EditorHome,
        EditorEnd,
        EditorSelectHome,
        EditorSelectEnd,
        EditorDocHome,
        EditorDocEnd,
        EditorTab,
        EditorShiftTab
    ]
);

/// Which text field a context menu edits, for the sync its edits owe the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Title,
    FindQuery,
    FindReplace,
}

/// The inspector's two panels: `Format` (the selection's style) and `Document` (page setup).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorMode {
    Format,
    Document,
}

impl InspectorMode {
    /// The bar's inspector switch, as data.
    pub const ALL: [(Self, &'static str, IconGlyph); 2] =
        [(Self::Format, "Format", IconGlyph::Format), (Self::Document, "Document", IconGlyph::Doc)];
}

/// The navigator's two views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Pages,
    Outline,
}

impl NavTab {
    pub const ALL: [(Self, &'static str); 2] = [(Self::Pages, "Pages"), (Self::Outline, "Outline")];
}

/// A docked panel: open on `T`, or shut remembering the `T` it opens on again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dock<T> {
    Open(T),
    Shut(T),
}

impl<T: Copy + PartialEq> Dock<T> {
    pub fn shown(self) -> Option<T> {
        match self {
            Self::Open(t) => Some(t),
            Self::Shut(_) => None,
        }
    }

    pub fn view(self) -> T {
        match self {
            Self::Open(t) | Self::Shut(t) => t,
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Open(t) => Self::Shut(t),
            Self::Shut(t) => Self::Open(t),
        }
    }

    /// The bar's switch: choosing what is open shuts it; anything else opens on it.
    pub fn chose(self, t: T) -> Self {
        if self == Self::Open(t) { Self::Shut(t) } else { Self::Open(t) }
    }
}

/// The canvas zoom: `Fit` grows the page until it is a gutter from each docked panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    Fit,
    Percent(u16),
}

impl Zoom {
    /// Paper px per point on a desk `free` px wide for a page `page_w` points wide, to the hundredth
    /// so a window resize reuses the layout between steps.
    pub fn scale(self, free: f32, page_w: f32) -> f32 {
        let scale = match self {
            Self::Fit => ((free - Grid::PAGE_GUTTER * 2.) / page_w.max(1.)).clamp(Grid::ZOOM_FIT_MIN, Grid::ZOOM_FIT_MAX),
            Self::Percent(p) => f32::from(p) / 100.,
        };
        (scale * 100.).round() / 100.
    }

    /// The `Grid::ZOOM_STEPS` step after `scale` (`in_`) or before it, if there is one.
    pub fn step(scale: f32, in_: bool) -> Option<Self> {
        let pct = (scale * 100.).round() as u16;
        let mut steps = Grid::ZOOM_STEPS.into_iter();
        let next = if in_ { steps.find(|&z| z > pct) } else { steps.rev().find(|&z| z < pct) };
        next.map(Self::Percent)
    }
}

/// 3-tab sub-mode inside the Apple Pages `Format` inspector (`Style | Layout | More`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatTab {
    Style,
    Layout,
    More,
}

impl FormatTab {
    pub const ALL: [(Self, &'static str); 3] = [
        (Self::Style, "Style"),
        (Self::Layout, "Layout"),
        (Self::More, "More"),
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Style => 0,
            Self::Layout => 1,
            Self::More => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Layout,
            2 => Self::More,
            _ => Self::Style,
        }
    }
}

/// Which 3-column header/footer cell is hovered or actively edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandSlot {
    HeaderLeft,
    HeaderCenter,
    HeaderRight,
    FooterLeft,
    FooterCenter,
    FooterRight,
}

impl BandSlot {
    fn next_in_band(self) -> Self {
        match self {
            Self::HeaderLeft => Self::HeaderCenter,
            Self::HeaderCenter => Self::HeaderRight,
            Self::HeaderRight => Self::HeaderLeft,
            Self::FooterLeft => Self::FooterCenter,
            Self::FooterCenter => Self::FooterRight,
            Self::FooterRight => Self::FooterLeft,
        }
    }

    fn prev_in_band(self) -> Self {
        match self {
            Self::HeaderLeft => Self::HeaderRight,
            Self::HeaderCenter => Self::HeaderLeft,
            Self::HeaderRight => Self::HeaderCenter,
            Self::FooterLeft => Self::FooterRight,
            Self::FooterCenter => Self::FooterLeft,
            Self::FooterRight => Self::FooterCenter,
        }
    }
}

/// Explicit focus target inside the document canvas (`Body` flow vs 3-column `Band` cell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    Body,
    Band { page_idx: usize, slot: BandSlot },
}

/// The inspector seam's drag: idle, or held with where the drag began.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InspectorSeamState {
    Idle,
    Hovered,
    Dragging { start_x: f32, start_width: f32 },
}

/// A placed figure's arrival: it flies from the figure sheet onto the page along an arc, then pulses
/// where it landed.
pub(crate) enum FigureFlight {
    Flying { block_idx: usize, visual: ImageVisualKind, from_bounds: Bounds<Pixels>, progress: Implicit<f32> },
    Landed { block_idx: usize, ring: Implicit<f32> },
}

/// `design.ts`'s weights: the Font section's weight select.
const WEIGHTS: [(&str, FontWeight); 4] = [
    ("Regular", FontWeight::Regular),
    ("Medium", FontWeight::Medium),
    ("Semibold", FontWeight::SemiBold),
    ("Bold", FontWeight::Bold),
];

/// Window positions the overlays anchor to, captured as they lay out (window coordinates).
#[derive(Default)]
pub(crate) struct Anchors {
    /// The desk under the glass (the whole editor below the menu row).
    pub stage: Cell<Bounds<Pixels>>,
    /// The bar's Figure button: the figure sheet hangs from it.
    pub figure_button: Cell<Bounds<Pixels>>,
    /// The chosen tile's paper in the figure sheet: a placed figure flies from it.
    pub staged_tile: Cell<Bounds<Pixels>>,
    /// The figure sheet's own scroll, so a short window (landscape phone) scrolls the sheet
    /// instead of clipping its buttons past the window's bottom edge.
    pub figure_scroll: ScrollHandle,
}

/// Everything the stateful inspector widgets display, compared to skip redundant syncs.
#[derive(PartialEq)]
struct InspectorInputs {
    style: StyleDef,
    figure: Option<ImageVisualKind>,
    table: Option<(usize, usize)>,
    format: TextFormat,
    list: ListKind,
    styles: Vec<(StyleId, String)>,
    margins: everyword_core::Margins,
}

/// Caret auto-scroll lifecycle: a caret move or edit marks it `Pending`; the canvas prepaint scrolls
/// the caret into view and returns it to `Idle`, so free scrolling never snaps back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaretReveal {
    Idle,
    Pending,
}

/// Root view state for an open `everyword` editor window.
/// Every live editor shell, so app-level Quit can flush (or refuse) across all windows instead
/// of dropping failed saves silently (window close already blocks via `can_close`).
#[derive(Default)]
struct ShellRegistry(Vec<parallax::gpui::WeakEntity<EditorShell>>);

impl parallax::gpui::Global for ShellRegistry {}

/// The typed payload of the last in-app copy, keyed to the clipboard text it was copied
/// as: GPUI has no rich clipboard flavour on Linux (metadata is dropped and there is no
/// HTML entry), so same-session paste restores fonts/styles/tables from here while the
/// OS clipboard still carries plain text for other apps. A mismatch means something else
/// was copied since, and paste falls back to plain text.
struct RichClipboard {
    text: String,
    blocks: Vec<Block>,
}

impl parallax::gpui::Global for RichClipboard {}

/// Whether the clipboard holds anything paste can use: text, an image, or file paths
/// (image/text files). The old text-only check showed Paste disabled for image clipboards.
fn clipboard_has_content(cx: &App) -> bool {
    cx.read_from_clipboard().is_some_and(|item| {
        item.entries.iter().any(|entry| match entry {
            ClipboardEntry::String(text) => !text.text.is_empty(),
            ClipboardEntry::Image(_) => true,
            ClipboardEntry::ExternalPaths(paths) => !paths.paths().is_empty(),
        })
    })
}

/// The Document panel's vault listings. Rendering reads this cache; it is refreshed
/// only when dirty (a save landed, a snapshot was taken) — never per frame, so listing
/// the vault costs a disk read per mutation, not per keystroke.
#[derive(Default)]
pub(crate) struct VaultCache {
    documents: Vec<everyword_store::DocumentInfo>,
    snapshots: Vec<everyword_store::SnapshotHeader>,
    dirty: bool,
}

pub struct EditorShell {
    pub(crate) document: Document,
    pub(crate) history: EditHistory,
    pub(crate) save_state: SaveState,
    pub inspector: Dock<InspectorMode>,
    pub format_tab: FormatTab,
    pub navigator: Dock<NavTab>,
    /// The chrome shape at the last seen window width; crossing into Compact shuts both panels.
    layout_mode: LayoutMode,
    /// The window width at the last render, in px. Overlay geometry reads this — never the stage
    /// anchor, which lags a resize by a frame and would place the first frame off-window.
    viewport_w: f32,
    /// The window height at the last render, in px (the figure sheet caps itself to it).
    viewport_h: f32,
    /// Touch-density scale from the launch behaviour (1.0 pointer, up to 1.25 phone): the
    /// selection bar's size math follows the same scale the theme's controls use.
    touch_scale: f32,
    pub inspector_width: f32,
    inspector_width_anim: Implicit<f32>,
    seam_state: InspectorSeamState,
    /// Saves confirmed so far, autosave included: each one restarts the save dot's mint ring.
    saves: u32,
    figure_flight: Option<FigureFlight>,
    pub(crate) zoom: Zoom,
    pub(crate) anchors: Rc<Anchors>,
    pub(crate) selected_style: StyleId,
    pub(crate) edit_target: EditTarget,
    pub(crate) band_caret: usize,
    pub(crate) hovered_band: Option<(usize, BandSlot)>,
    pub(crate) sel_anchor: DocPos,
    pub(crate) sel_head: DocPos,
    /// Pending typing format at a collapsed cursor (`Ctrl+B`, color, etc. apply to newly typed text,
    /// never turning an entire existing paragraph bold).
    pub(crate) pending_format: Option<TextFormat>,
    /// Horizontal target X remembered across consecutive `Up`/`Down` visual-line steps.
    preferred_x: Option<Pixels>,
    marked_range: Option<Range<usize>>,
    /// Whether the canvas should scroll the caret into view at its next prepaint.
    pub(crate) caret_reveal: CaretReveal,
    pub(crate) find: FindState,
    /// Live writing diagnostics (squiggles + inspector fixes), recomputed on every edit
    /// through the single mutation path, like find matches.
    pub(crate) diagnostics: Rc<[TextDiagnostic]>,
    /// Which grammar engine produced `diagnostics` (system / built-in rules / local pack).
    pub(crate) grammar_backend: crate::language::GrammarBackend,
    /// Each downloadable ONNX pack's lifecycle (indexed by `ModelPackId::ALL` order).
    pub(crate) model_packs: [ModelPackState; 3],
    /// Read-aloud/dictation lifecycle; the canvas highlights the speaking range.
    pub(crate) speech_state: SpeechState,
    /// Names the user taught the checker, persisted in the vault dictionary.
    pub(crate) user_words: Vec<String>,
    tts: crate::language::OsTts,
    stt: crate::language::OsStt,
    /// Each running pack download's poll loop, keyed by pack: one slot per pack so
    /// starting a second download never drops (and cancels) the first one's loop.
    pack_tasks: std::collections::HashMap<everyword_core::ModelPackId, parallax::gpui::Task<()>>,
    /// The loaded grammar-pack session, created lazily the first time the Local
    /// model backend actually checks with a ready pack.
    gec: Option<std::sync::Arc<crate::ai::GecOnnx>>,
    /// Why the grammar pack failed to load, shown once when the backend is picked.
    gec_error: Option<String>,
    /// In-flight speech synthesis/transcription poll, while one runs.
    speech_task: Option<parallax::gpui::Task<()>>,
    /// What the inspector widgets last showed; see [`EditorShell::sync_inspector_widgets`].
    inspector_synced: Option<InspectorInputs>,
    pub(crate) find_options: FindOptions,
    /// The find field's text, mirrored so matches can be recomputed on every document edit.
    pub(crate) find_query: String,
    pub(crate) find_field: Entity<TextField>,
    pub(crate) replace_field: Entity<TextField>,
    /// Vault browser search text (Document panel), mirrored for filtering on each render.
    pub(crate) vault_query: String,
    pub(crate) vault_query_field: Entity<TextField>,
    /// Tags editor (Document panel): comma-separated, applied on submit/blur.
    pub(crate) tags_field: Entity<TextField>,
    /// Folder editor (Document panel): applied on submit/blur.
    pub(crate) folder_field: Entity<TextField>,
    is_dragging: bool,
    doc_focus: FocusHandle,
    pub(crate) fonts: FontCatalog,
    pub(crate) doc_layout: Rc<DocumentLayout>,
    layout_source: Option<(Rc<Document>, f32)>,
    document_counts: (usize, usize),
    pub(crate) image_staging: ImageStagingState,
    vault: Option<Vault>,
    vault_cache: std::cell::RefCell<VaultCache>,
    autosave: Option<parallax::gpui::Task<()>>,
    /// When the current dirty run began: autosave debounces 600ms from the last edit but never
    /// waits past 3s from here, so continuous typing still reaches disk (and a crash inside a
    /// long typing burst loses seconds, not minutes).
    dirty_since: Option<Instant>,
    /// When the crash journal was last written. The journal duplicates the whole document
    /// (imported image bytes included), so writing it on every keystroke serializes megabytes
    /// and fsyncs per character; a 250 ms cadence bounds a crash loss to that window instead.
    last_journal: Option<Instant>,
    /// A failed-save retry timer is already pending, so failures don't stack timers.
    save_retry_pending: bool,
    /// The vault exists on this platform but failed to open (as opposed to the web's
    /// intentionally vault-less session): unsaved work must warn once before close.
    vault_failed_open: bool,
    close_warned_without_vault: bool,
    /// The last snapshot save, so a burst of clicks writes one version instead of ten.
    last_snapshot: Option<Instant>,
    /// The last custom style created, so a mashed button does not litter ten styles.
    last_style_created: Option<Instant>,
    pub(crate) saved_style_sets: Vec<String>,
    pub(crate) status_note: Option<String>,
    /// The timer that clears the transient HUD note (a newer note replaces it).
    status_note_task: Option<parallax::gpui::Task<()>>,
    canvas_scroll: ScrollHandle,
    inspector_content: Entity<InspectorContent>,

    // Stateful Parallax widget entities
    title_field: Entity<TextField>,
    pub(crate) style_select: Entity<SelectState>,
    pub(crate) font_family_select: Entity<SelectState>,
    pub(crate) font_weight_select: Entity<SelectState>,
    pub(crate) font_size_spin: Entity<SpinButtonState>,
    pub(crate) char_style_select: Entity<SelectState>,
    pub(crate) line_height_spin: Entity<SpinButtonState>,
    pub(crate) space_before_spin: Entity<SpinButtonState>,
    pub(crate) space_after_spin: Entity<SpinButtonState>,
    pub(crate) list_kind_select: Entity<SelectState>,
    pub(crate) next_style_select: Entity<SelectState>,
    pub(crate) prefix_select: Entity<SelectState>,
    pub(crate) number_format_select: Entity<SelectState>,
    pub(crate) figure_kind_select: Entity<SelectState>,
    pub(crate) indent_pt_spin: Entity<SpinButtonState>,
    pub(crate) padding_pt_spin: Entity<SpinButtonState>,
    pub(crate) margin_top_spin: Entity<SpinButtonState>,
    pub(crate) margin_bottom_spin: Entity<SpinButtonState>,
    pub(crate) margin_side_spin: Entity<SpinButtonState>,
    pub(crate) table_rows_spin: Entity<SpinButtonState>,
    pub(crate) table_cols_spin: Entity<SpinButtonState>,
    _widget_subs: Vec<Subscription>,
}

impl Focusable for EditorShell {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.doc_focus.clone()
    }
}

impl EditorShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_document(Document::from_template(TemplateKind::Essay), window, cx)
    }

    pub fn new_with_document(
        document: Document,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (vault, failed) = match Vault::default_root() {
            Some(root) => match Vault::open(root) {
                Ok(vault) => (Some(vault), false),
                Err(_) => (None, true),
            },
            None => (None, false),
        };
        let mut shell = Self::with_vault(document, vault, window, cx);
        shell.vault_failed_open = failed;
        shell
    }

    pub fn with_vault(document: Document, vault: Option<Vault>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fonts = FontCatalog::resolve(cx);
        // A reopened document starts at its beginning, caret visible at the top — not parked at
        // the last block's end while the canvas shows page 1.
        let initial_pos = DocPos::default();
        let initial_style = document
            .blocks
            .get(initial_pos.block_idx)
            .map(|b| b.style.clone())
            .unwrap_or_else(|| StyleId::new("body"));

        let saved_style_sets = vault
            .as_ref()
            .and_then(|v| v.list_style_sets().ok())
            .unwrap_or_default();

        let weak = cx.weak_entity();
        cx.default_global::<ShellRegistry>().0.push(weak);

        let mut subs = Vec::new();
        subs.push(cx.on_release(|this, _| {
            if !matches!(this.save_state, SaveState::Saved { .. })
                && let Some(vault) = this.vault.clone()
                && let Err(error) = vault.save_document(&mut this.document) {
                log::error!("Saving document on close failed: {error}");
            } else if let Some(vault) = &this.vault {
                let _ = vault.save_history(&this.document.id, &this.history);
                let _ = vault.clear_journal(&this.document.id);
            }
        }));
        subs.push(cx.on_app_quit(|this, cx| {
            if !matches!(this.save_state, SaveState::Saved { .. }) {
                this.flush_save(cx);
            }
            async {}
        }));

        let initial_title = document.title.clone();
        let initial_tags = document.tags.join(", ");
        window.set_window_title(if initial_title.trim().is_empty() {
            "everyword"
        } else {
            &initial_title
        });
        let find_field = find::new_field("find-query-field", "Find", cx);
        let replace_field = find::new_field("find-replace-field", "Replace with", cx);
        subs.push(cx.subscribe_in(
            &find_field,
            window,
            |this, field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Change => {
                    this.find_query = field.read(cx).text().to_string();
                    this.refresh_find();
                    this.select_current_match(window, cx);
                }
                TextFieldEvent::Submit => this.step_find(true, window, cx),
                _ => {}
            },
        ));
        // `.doc-title`: always editable. Geometry only here — every colour (ink text, ink-2
        // "Untitled" placeholder, well fills, the thin violet focus ring) comes from the
        // per-appearance theme. Colours captured into this entity at construction once drew
        // the wrong appearance's ink here, dark on dark and unreadable.
        let title_field = cx.new(|cx| {
            let mut tf = TextField::new("doc-title-field", cx)
                .label("Document title")
                .placeholder("Untitled")
                .part(TextFieldPart::Field, |s| {
                    s.rounded(px(Grid::CONTROL_RADIUS))
                        .border_1()
                        .px(px(Grid::U * 2.))
                        .py(px(0.))
                        .h(px(Grid::CONTROL_BAR_H))
                        .min_h(px(Grid::CONTROL_BAR_H))
                })
                .part(TextFieldPart::Input, |s| {
                    s.text_size(px(Grid::TEXT_LABEL)).font_weight(GpuiFontWeight::MEDIUM)
                })
                .part(TextFieldPart::Placeholder, |s| {
                    s.text_size(px(Grid::TEXT_LABEL)).font_weight(GpuiFontWeight::MEDIUM)
                });
            tf.set_text(&initial_title, window, cx);
            // `set_text` leaves the caret at the end, which scrolls a narrow field to show the
            // tail (a title read as "ystems Notes"). Show the beginning until the user edits it.
            tf.set_selection(parallax::ext::text_selection::Selection::collapsed(0), window, cx);
            tf
        });
        subs.push(cx.subscribe_in(
            &title_field,
            window,
            |this, field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Change => {
                    // An emptied title is a real state (the field's placeholder says "Untitled"):
                    // clearing it must clear the document and window titles too, not silently
                    // revert on the next sync.
                    let t = field.read(cx).text().to_string();
                    window.set_window_title(if t.trim().is_empty() { "everyword" } else { &t });
                    this.edit(EditGroup::Typing, cx, |d| d.title = t);
                }
                TextFieldEvent::Submit => {
                    this.history.seal();
                    window.focus(&this.doc_focus, cx);
                    cx.notify();
                }
                TextFieldEvent::Blur => this.history.seal(),
                _ => {}
            },
        ));

        // Paragraph style
        let style_items: Vec<SelectItem> =
            document.styles.ordered_styles().iter().map(|st| SelectItem::new(st.name.clone())).collect();
        let style_select = cx.new(|cx| SelectState::new(style_items, Some(0), cx));
        subs.push(cx.subscribe_in(&style_select, window, |this, _, event: &SelectEvent, window, cx| {
            let SelectEvent::Change(Some(idx)) = event else {
                return;
            };
            let id = this.document.styles.ordered_styles().get(*idx).map(|st| st.id.clone());
            if let Some(id) = id {
                this.select_and_apply_style(id, window, cx);
            }
        }));

        // Font Family Select
        let font_items: Vec<SelectItem> = fonts
            .choices
            .iter()
            .map(|(_, label)| SelectItem::new(label.clone()))
            .collect();
        let font_family_select = cx.new(|cx| SelectState::new(font_items, Some(0), cx));
        subs.push(cx.subscribe_in(
            &font_family_select,
            window,
            |this, _, event: &SelectEvent, window, cx| {
                let SelectEvent::Change(Some(idx)) = event else {
                    return;
                };
                if let Some((key, _)) = this.fonts.choices.get(*idx).cloned() {
                    this.apply_font_family_choice(key, window, cx);
                }
            },
        ));

        // Font weight
        let weight_items: Vec<SelectItem> = WEIGHTS.iter().map(|(label, _)| SelectItem::new(*label)).collect();
        let font_weight_select = cx.new(|cx| SelectState::new(weight_items, Some(0), cx));
        subs.push(cx.subscribe_in(&font_weight_select, window, |this, _, event: &SelectEvent, window, cx| {
            let SelectEvent::Change(Some(idx)) = event else {
                return;
            };
            if let Some(&(_, weight)) = WEIGHTS.get(*idx) {
                this.apply_font_weight_choice(weight, window, cx);
            }
        }));

        // Font Size SpinButton
        let font_size_spin = cx.new(|cx| {
            SpinButtonState::new(12.5, "Font size", window, cx)
                .range(8.0, 72.0)
                .steps(0.5, 4.0)
                .digits(1)
        });
        subs.push(cx.subscribe_in(
            &font_size_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(val) = event else {
                    return;
                };
                let pt = (*val as f32).clamp(8.0, 72.0);
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| def.font_size_pt = pt);
            },
        ));

        // Character Styles Select
        let char_items: Vec<SelectItem> = CharacterStyle::ALL
            .iter()
            .map(|(_, label)| SelectItem::new(*label))
            .collect();
        let char_style_select = cx.new(|cx| SelectState::new(char_items, Some(0), cx));
        subs.push(cx.subscribe_in(
            &char_style_select,
            window,
            |this, _, event: &SelectEvent, window, cx| {
                let SelectEvent::Change(Some(idx)) = event else {
                    return;
                };
                if let Some(&(cs, _)) = CharacterStyle::ALL.get(*idx) {
                    this.apply_char_format(EditGroup::Discrete, window, cx, |f| f.char_style = cs);
                }
            },
        ));

        // Spacing SpinButtons
        let line_height_spin = cx.new(|cx| {
            SpinButtonState::new(1.5, "Line spacing", window, cx)
                .range(1.0, 3.0)
                .steps(0.1, 0.5)
                .digits(1)
        });
        subs.push(cx.subscribe_in(
            &line_height_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    def.line_height = (*v as f32).clamp(1.0, 3.0);
                });
            },
        ));

        let space_before_spin = cx.new(|cx| {
            SpinButtonState::new(0.0, "Before paragraph", window, cx)
                .range(0.0, 72.0)
                .steps(2.0, 8.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &space_before_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    def.space_before_pt = (*v as f32).clamp(0.0, 72.0);
                });
            },
        ));

        let space_after_spin = cx.new(|cx| {
            SpinButtonState::new(8.0, "After paragraph", window, cx)
                .range(0.0, 72.0)
                .steps(2.0, 8.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &space_after_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    def.space_after_pt = (*v as f32).clamp(0.0, 72.0);
                });
            },
        ));

        // Bullets & Lists Select
        let list_items: Vec<SelectItem> = ListKind::ALL
            .iter()
            .map(|(_, label)| SelectItem::new(*label))
            .collect();
        let list_kind_select = cx.new(|cx| SelectState::new(list_items, Some(0), cx));
        subs.push(cx.subscribe_in(
            &list_kind_select,
            window,
            |this, _, event: &SelectEvent, window, cx| {
                let SelectEvent::Change(Some(idx)) = event else {
                    return;
                };
                if let Some(&(kind, _)) = ListKind::ALL.get(*idx) {
                    this.apply_list_kind(kind, window, cx);
                }
            },
        ));

        // Following Paragraph Style Select
        let next_items = Self::build_next_style_items(&document);
        let next_style_select = cx.new(|cx| SelectState::new(next_items, Some(0), cx));
        subs.push(cx.subscribe_in(
            &next_style_select,
            window,
            |this, _, event: &SelectEvent, window, cx| {
                let SelectEvent::Change(Some(idx)) = event else {
                    return;
                };
                let ordered: Vec<StyleId> = this
                    .document
                    .styles
                    .ordered_styles()
                    .into_iter()
                    .map(|s| s.id.clone())
                    .collect();
                let next_target = if *idx == 0 {
                    None
                } else {
                    ordered.get(idx - 1).cloned()
                };
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| def.next_style = next_target);
            },
        ));

        // Numbering prefix and format
        let prefix_items: Vec<SelectItem> =
            inspector::PREFIXES.iter().map(|(prefix, _)| SelectItem::new(format!("{prefix}1"))).collect();
        let prefix_select = cx.new(|cx| SelectState::new(prefix_items, Some(0), cx));
        subs.push(cx.subscribe_in(&prefix_select, window, |this, _, event: &SelectEvent, window, cx| {
            let SelectEvent::Change(Some(idx)) = event else {
                return;
            };
            if let Some(&(prefix, suffix)) = inspector::PREFIXES.get(*idx) {
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    if let Some(num) = &mut def.numbering {
                        num.prefix = prefix.to_string();
                        num.suffix = suffix.to_string();
                    }
                });
            }
        }));
        let format_items: Vec<SelectItem> =
            inspector::NUMBER_FORMATS.iter().map(|(_, label)| SelectItem::new(*label)).collect();
        let number_format_select = cx.new(|cx| SelectState::new(format_items, Some(0), cx));
        subs.push(cx.subscribe_in(&number_format_select, window, |this, _, event: &SelectEvent, window, cx| {
            let SelectEvent::Change(Some(idx)) = event else {
                return;
            };
            if let Some(&(format, _)) = inspector::NUMBER_FORMATS.get(*idx) {
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    if let Some(num) = &mut def.numbering {
                        num.format = format;
                    }
                });
            }
        }));

        // Figure kind
        let kind_items: Vec<SelectItem> =
            inspector::FIGURE_KINDS.iter().map(|(_, label)| SelectItem::new(*label)).collect();
        let figure_kind_select = cx.new(|cx| SelectState::new(kind_items, Some(0), cx));
        subs.push(cx.subscribe_in(&figure_kind_select, window, |this, _, event: &SelectEvent, _, cx| {
            let SelectEvent::Change(Some(idx)) = event else {
                return;
            };
            if let Some(&(kind, _)) = inspector::FIGURE_KINDS.get(*idx) {
                let at = this.sel_head.block_idx;
                this.edit(EditGroup::Discrete, cx, |d| {
                    if let Some(BlockKind::Image(img)) = d.blocks.get_mut(at).map(|b| &mut b.kind) {
                        img.visual = kind;
                    }
                });
            }
        }));

        // Layout Indents & Padding SpinButtons
        let indent_pt_spin = cx.new(|cx| {
            SpinButtonState::new(0.0, "Style indent", window, cx)
                .range(0.0, 144.0)
                .steps(6.0, 18.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &indent_pt_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    def.indent_pt = (*v as f32).clamp(0.0, 144.0);
                });
            },
        ));

        let padding_pt_spin = cx.new(|cx| {
            SpinButtonState::new(0.0, "Block inset", window, cx)
                .range(0.0, 36.0)
                .steps(2.0, 6.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &padding_pt_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                let id = this.selected_style.clone();
                this.mutate_style(&id, window, cx, |def| {
                    def.decoration.padding_pt = (*v as f32).clamp(0.0, 36.0);
                });
            },
        ));

        // Document Margin SpinButtons
        let margin_top_spin = cx.new(|cx| {
            SpinButtonState::new(f64::from(document.page_setup.margins.top_pt), "Top margin", window, cx)
                .range(24.0, 144.0)
                .steps(4.0, 12.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &margin_top_spin,
            window,
            |this, _, event: &SpinButtonEvent, _, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                this.edit(EditGroup::Discrete, cx, |d| d.page_setup.margins.top_pt = *v as f32);
            },
        ));

        let margin_bottom_spin = cx.new(|cx| {
            SpinButtonState::new(
                f64::from(document.page_setup.margins.bottom_pt),
                "Bottom margin",
                window,
                cx,
            )
            .range(24.0, 144.0)
            .steps(4.0, 12.0)
            .digits(0)
        });
        subs.push(cx.subscribe_in(
            &margin_bottom_spin,
            window,
            |this, _, event: &SpinButtonEvent, _, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                this.edit(EditGroup::Discrete, cx, |d| d.page_setup.margins.bottom_pt = *v as f32);
            },
        ));

        let margin_side_spin = cx.new(|cx| {
            SpinButtonState::new(
                f64::from(document.page_setup.margins.left_pt),
                "Side margins",
                window,
                cx,
            )
            .range(24.0, 144.0)
            .steps(4.0, 12.0)
            .digits(0)
        });
        subs.push(cx.subscribe_in(
            &margin_side_spin,
            window,
            |this, _, event: &SpinButtonEvent, _, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                this.edit(EditGroup::Discrete, cx, |d| {
                    d.page_setup.margins.left_pt = *v as f32;
                    d.page_setup.margins.right_pt = *v as f32;
                });
            },
        ));

        // Table rows and columns: the stepper sets a count; rows and columns come and go at the end.
        let table_spin = |label: &'static str, max: f64, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| SpinButtonState::new(2.0, label, window, cx).range(1.0, max).steps(1.0, 1.0).digits(0))
        };
        let table_rows_spin = table_spin("Rows", 48.0, window, cx);
        let table_cols_spin = table_spin("Columns", 8.0, window, cx);
        type Axis = (fn(&TableBlock) -> usize, fn(&mut TableBlock), fn(&mut TableBlock));
        let axes: [(&Entity<SpinButtonState>, Axis); 2] = [
            (&table_rows_spin, (|t| t.rows, TableBlock::add_row, TableBlock::remove_row)),
            (&table_cols_spin, (|t| t.cols, TableBlock::add_col, TableBlock::remove_col)),
        ];
        for (spin, (count, grow, shrink)) in axes {
            subs.push(cx.subscribe_in(spin, window, move |this, _, event: &SpinButtonEvent, _, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                let want = v.round().max(1.0) as usize;
                this.mutate_active_table(cx, |t| {
                    // Bounded: a table refuses to lose its last row or column.
                    for _ in 0..64 {
                        match count(t).cmp(&want) {
                            std::cmp::Ordering::Less => grow(t),
                            std::cmp::Ordering::Greater => shrink(t),
                            std::cmp::Ordering::Equal => break,
                        }
                    }
                });
            }));
        }

        let doc_focus = cx.focus_handle();
        window.focus(&doc_focus, cx);

        let vault_query_field = find::new_field("vault-search-field", "Search vault", cx);
        subs.push(cx.subscribe_in(
            &vault_query_field,
            window,
            |this, field, _event: &TextFieldEvent, _window, cx| {
                this.vault_query = field.read(cx).text().to_string();
                cx.notify();
            },
        ));
        let tags_field = find::new_field("doc-tags-field", "Tags, comma separated", cx);
        tags_field.update(cx, |f, cx| {
            f.set_text(&initial_tags, window, cx);
            f.set_selection(parallax::ext::text_selection::Selection::collapsed(0), window, cx);
        });
        subs.push(cx.subscribe_in(
            &tags_field,
            window,
            |this, field, event: &TextFieldEvent, _window, cx| {
                if matches!(event, TextFieldEvent::Submit | TextFieldEvent::Blur) {
                    let raw = field.read(cx).text().to_string();
                    let tags: Vec<String> = raw
                        .split(',')
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect();
                    this.edit(EditGroup::Discrete, cx, |d| d.tags = tags);
                }
            },
        ));
        let initial_folder = document.folder.clone();
        let folder_field = find::new_field("doc-folder-field", "Folder", cx);
        folder_field.update(cx, |f, cx| {
            f.set_text(&initial_folder, window, cx);
            f.set_selection(parallax::ext::text_selection::Selection::collapsed(0), window, cx);
        });
        subs.push(cx.subscribe_in(
            &folder_field,
            window,
            |this, field, event: &TextFieldEvent, _window, cx| {
                if matches!(event, TextFieldEvent::Submit | TextFieldEvent::Blur) {
                    let folder = field.read(cx).text().trim().to_string();
                    this.edit(EditGroup::Discrete, cx, |d| d.folder = folder);
                }
            },
        ));

        let owner = cx.entity();
        let inspector_content = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            InspectorContent { owner: owner.downgrade(), scroll: ScrollHandle::new() }
        });

        // A phone-width first frame starts with both panels shut behind their bar buttons.
        let initial_mode = LayoutMode::from_width(window.viewport_size().width.as_f32());
        let panels_open = initial_mode.panels_open_by_default();
        let history_doc_id = document.id.clone();
        let initial_packs = crate::language::pack_states(vault.as_ref());
        let initial_user_words = vault.as_ref().and_then(|v| v.load_user_words().ok()).unwrap_or_default();
        let mut shell = Self {
            document_counts: document.word_and_char_count(),
            document,
            history: vault
                .as_ref()
                .and_then(|v| v.load_history(&history_doc_id).ok().flatten())
                .unwrap_or_else(|| EditHistory::new(120)),
            save_state: SaveState::Saved { revision: 1 },
            inspector: if panels_open { Dock::Open(InspectorMode::Format) } else { Dock::Shut(InspectorMode::Format) },
            format_tab: FormatTab::Style,
            navigator: if panels_open { Dock::Open(NavTab::Pages) } else { Dock::Shut(NavTab::Pages) },
            layout_mode: initial_mode,
            viewport_w: window.viewport_size().width.as_f32(),
            viewport_h: window.viewport_size().height.as_f32(),
            touch_scale: cx
                .try_global::<LaunchBehaviour>()
                .map_or(1.0, |b| crate::theme::touch_control_scale(&b.0)),
            inspector_width: Grid::INSPECTOR_DEFAULT_W,
            inspector_width_anim: Implicit::new(Grid::INSPECTOR_DEFAULT_W),
            seam_state: InspectorSeamState::Idle,
            saves: 0,
            figure_flight: None,
            zoom: Zoom::Fit,
            anchors: Rc::default(),
            selected_style: initial_style,
            edit_target: EditTarget::Body,
            band_caret: 0,
            hovered_band: None,
            sel_anchor: initial_pos,
            sel_head: initial_pos,
            pending_format: None,
            preferred_x: None,
            marked_range: None,
            is_dragging: false,
            doc_focus,
            fonts,
            doc_layout: Rc::default(),
            layout_source: None,
            image_staging: ImageStagingState::Closed,
            vault,
            autosave: None,
            dirty_since: None,
            last_journal: None,
            save_retry_pending: false,
            vault_failed_open: false,
            close_warned_without_vault: false,
            last_snapshot: None,
            last_style_created: None,
            saved_style_sets,
            status_note: None,
            status_note_task: None,
            canvas_scroll: ScrollHandle::new(),
            caret_reveal: CaretReveal::Idle,
            find: FindState::Closed,
            diagnostics: Rc::from([]),
            grammar_backend: crate::language::default_backend(everyword_core::Platform::current()),
            model_packs: initial_packs,
            speech_state: SpeechState::Idle,
            user_words: initial_user_words,
            tts: crate::language::OsTts::default(),
            stt: crate::language::OsStt::default(),
            pack_tasks: std::collections::HashMap::new(),
            vault_cache: std::cell::RefCell::new(VaultCache { dirty: true, ..VaultCache::default() }),
            gec: None,
            gec_error: None,
            speech_task: None,
            inspector_synced: None,
            find_options: FindOptions::default(),
            find_query: String::new(),
            find_field,
            replace_field,
            vault_query: String::new(),
            vault_query_field,
            tags_field,
            folder_field,
            inspector_content,
            title_field,
            style_select,
            font_family_select,
            font_weight_select,
            font_size_spin,
            char_style_select,
            line_height_spin,
            space_before_spin,
            space_after_spin,
            list_kind_select,
            next_style_select,
            prefix_select,
            number_format_select,
            figure_kind_select,
            indent_pt_spin,
            padding_pt_spin,
            margin_top_spin,
            margin_bottom_spin,
            margin_side_spin,
            table_rows_spin,
            table_cols_spin,
            _widget_subs: subs,
        };
        shell.sync_inspector_widgets(window, cx);
        shell.refresh_diagnostics();
        shell
    }

    // ── Public inspection getters for GPUI self-tests & headless visual tests ──

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn doc_layout(&self) -> &DocumentLayout {
        &self.doc_layout
    }

    pub fn selection(&self) -> (DocPos, DocPos) {
        self.ordered_selection()
    }

    pub fn caret(&self) -> DocPos {
        self.sel_head
    }

    pub fn pending_format(&self) -> Option<&TextFormat> {
        self.pending_format.as_ref()
    }

    /// The live writing diagnostics (squiggles) for the current document and engine.
    pub fn diagnostics(&self) -> &[TextDiagnostic] {
        &self.diagnostics
    }

    /// The read-aloud/dictation lifecycle value (idle, speaking range, listening…).
    pub fn speech_state(&self) -> &SpeechState {
        &self.speech_state
    }

    /// The transient HUD note currently shown (`Saved snapshot`, a copy, an error), if any.
    pub fn status_note(&self) -> Option<&str> {
        self.status_note.as_deref()
    }

    pub fn image_staging(&self) -> &ImageStagingState {
        &self.image_staging
    }

    /// The Find & Replace query and replacement fields.
    pub fn find_fields(&self) -> (Entity<TextField>, Entity<TextField>) {
        (self.find_field.clone(), self.replace_field.clone())
    }

    /// The bar's document-title field (its selection decides which end of a long title shows).
    pub fn document_title_field(&self) -> Entity<TextField> {
        self.title_field.clone()
    }

    pub fn set_caret_for_test(&mut self, pos: DocPos, window: &mut Window, cx: &mut Context<Self>) {
        self.set_caret(pos, window, cx);
        cx.notify();
    }

    pub fn set_selection_for_test(
        &mut self,
        anchor: DocPos,
        head: DocPos,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_target = EditTarget::Body;
        self.sel_anchor = anchor;
        self.sel_head = head;
        self.pending_format = None;
        self.preferred_x = None;
        self.sync_selected_style_and_widgets(window, cx);
        cx.notify();
    }

    pub fn open_image_staging_for_test(
        &mut self,
        visual: ImageVisualKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stage_figure(visual, window, cx);
    }

    /// Forces the built-in rule engine (the platform default differs: macOS/Windows
    /// start on the OS checker, which the headless tests cannot link).
    pub fn use_rules_engine_for_test(&mut self, cx: &mut Context<Self>) {
        self.grammar_backend = crate::language::GrammarBackend::Rules;
        self.refresh_diagnostics();
        cx.notify();
    }

    pub fn load_template_for_test(
        &mut self,
        template: TemplateKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_template(template, window, cx);
    }

    /// The reopen path marks a journal-recovered document dirty so its edits are written to the
    /// vault (a `Saved`-state recovered copy would be journal-cleared on close without a save).
    pub fn note_recovered_session(&mut self, cx: &mut Context<Self>) {
        self.mark_dirty(cx);
        self.note("Recovered unsaved edits from the last session", cx);
    }

    /// Shows a transient note in the HUD for a few seconds (`Saved snapshot`, a copy, an error).
    /// A newer note replaces both the text and its timer.
    pub(crate) fn note(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.status_note = Some(text.clone());
        let timer = cx.background_executor().timer(Duration::from_secs(5));
        self.status_note_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if this.status_note.as_deref() == Some(text.as_str()) {
                    this.status_note = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn build_next_style_items(doc: &Document) -> Vec<SelectItem> {
        let mut items = vec![SelectItem::new("Same Style")];
        for s in doc.styles.ordered_styles() {
            items.push(SelectItem::new(s.name.clone()));
        }
        items
    }

    fn ordered_selection(&self) -> (DocPos, DocPos) {
        if self.sel_anchor <= self.sel_head {
            (self.sel_anchor, self.sel_head)
        } else {
            (self.sel_head, self.sel_anchor)
        }
    }

    pub(crate) fn effective_typing_format(&self) -> TextFormat {
        if let Some(pending) = &self.pending_format {
            return pending.clone();
        }
        let Some(block) = self.document.blocks.get(self.sel_head.block_idx) else {
            return TextFormat::default();
        };
        let (start, end) = self.ordered_selection();
        let probe_offset = if start < end && start.block_idx == self.sel_head.block_idx {
            start.offset + 1
        } else {
            self.sel_head.offset
        };
        self.document.format_at(block.id, probe_offset)
    }

    fn sync_selected_style_and_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(block) = self.document.blocks.get(self.sel_head.block_idx) {
            self.selected_style = block.style.clone();
        }
        self.sync_inspector_widgets(window, cx);
    }

    /// Mirrors the document's identity (title, tags, folder) into its bar/Document-panel fields.
    /// Called after undo, snapshot restore and template loads: those replace the document behind
    /// the fields, whose stale text would otherwise be written back on the next blur.
    fn sync_identity_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use parallax::ext::text_selection::Selection;
        let fields = [
            (self.title_field.clone(), self.document.title.clone()),
            (self.tags_field.clone(), self.document.tags.join(", ")),
            (self.folder_field.clone(), self.document.folder.clone()),
        ];
        for (field, text) in fields {
            field.update(cx, |f, cx| {
                f.set_text(&text, window, cx);
                f.set_selection(Selection::collapsed(0), window, cx);
            });
        }
    }

    /// Synchronizes all stateful Parallax widgets in the Inspector without emitting change events.
    /// Skipped when nothing they show changed, so plain caret moves cost no widget updates.
    fn sync_inspector_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = self
            .document
            .styles
            .get(&self.selected_style)
            .cloned()
            .unwrap_or_else(StyleDef::body);
        let fmt = self.effective_typing_format();
        let figure = match self.document.blocks.get(self.sel_head.block_idx).map(|b| &b.kind) {
            Some(BlockKind::Image(img)) => Some(img.visual),
            _ => None,
        };
        let table = match self.document.blocks.get(self.sel_head.block_idx).map(|b| &b.kind) {
            Some(BlockKind::Table(t)) => Some((t.rows, t.cols)),
            _ => None,
        };
        let inputs = InspectorInputs {
            style: style.clone(),
            figure,
            table,
            format: fmt.clone(),
            list: self.document.effective_list_kind(self.sel_head.block_idx),
            styles: self.document.styles.ordered_styles().into_iter().map(|s| (s.id.clone(), s.name.clone())).collect(),
            margins: self.document.page_setup.margins,
        };
        if self.inspector_synced.as_ref() == Some(&inputs) {
            return;
        }
        self.inspector_synced = Some(inputs);

        // 1. Font Family
        let fam_key = fmt
            .font_family
            .as_deref()
            .unwrap_or(style.font_family.as_str());
        let fam_idx = self
            .fonts
            .choices
            .iter()
            .position(|(k, _)| k == fam_key)
            .unwrap_or(0);
        self.font_family_select
            .update(cx, |s, cx| s.set_selected_index(Some(fam_idx), cx));

        // 2. Paragraph style and font weight
        let ordered = self.document.styles.ordered_styles();
        let style_items: Vec<SelectItem> = ordered.iter().map(|st| SelectItem::new(st.name.clone())).collect();
        let style_idx = ordered.iter().position(|st| st.id == style.id);
        self.style_select.update(cx, |s, cx| {
            s.set_items(style_items, window, cx);
            s.set_selected_index(style_idx, cx);
        });
        let weight_idx = WEIGHTS.iter().position(|(_, w)| *w == style.font_weight).unwrap_or(0);
        self.font_weight_select.update(cx, |s, cx| s.set_selected_index(Some(weight_idx), cx));

        // 3. Font Size, Spacing, Indents
        self.font_size_spin.update(cx, |s, cx| {
            s.set_value(f64::from(style.font_size_pt), window, cx)
        });
        self.line_height_spin.update(cx, |s, cx| {
            s.set_value(f64::from(style.line_height), window, cx)
        });
        self.space_before_spin.update(cx, |s, cx| {
            s.set_value(f64::from(style.space_before_pt), window, cx)
        });
        self.space_after_spin.update(cx, |s, cx| {
            s.set_value(f64::from(style.space_after_pt), window, cx)
        });
        self.indent_pt_spin.update(cx, |s, cx| {
            s.set_value(f64::from(style.indent_pt), window, cx)
        });
        self.padding_pt_spin.update(cx, |s, cx| {
            s.set_value(f64::from(style.decoration.padding_pt), window, cx)
        });

        // 4. Character Style & Color
        let cs_idx = CharacterStyle::ALL
            .iter()
            .position(|(cs, _)| *cs == fmt.char_style)
            .unwrap_or(0);
        self.char_style_select
            .update(cx, |s, cx| s.set_selected_index(Some(cs_idx), cx));


        // 5. Bullets & Lists
        let eff_list = self.document.effective_list_kind(self.sel_head.block_idx);
        let list_idx = ListKind::ALL
            .iter()
            .position(|(k, _)| *k == eff_list)
            .unwrap_or(0);
        self.list_kind_select
            .update(cx, |s, cx| s.set_selected_index(Some(list_idx), cx));

        // 6. Following Paragraph Style
        let next_items = Self::build_next_style_items(&self.document);
        let ordered: Vec<StyleId> = self
            .document
            .styles
            .ordered_styles()
            .into_iter()
            .map(|s| s.id.clone())
            .collect();
        let next_idx = style
            .next_style
            .as_ref()
            .and_then(|target| ordered.iter().position(|id| id == target).map(|i| i + 1))
            .unwrap_or(0);
        self.next_style_select.update(cx, |s, cx| {
            s.set_items(next_items, window, cx);
            s.set_selected_index(Some(next_idx), cx);
        });

        // 7. Numbering and figure kind
        if let Some(num) = &style.numbering {
            let prefix_idx = inspector::PREFIXES.iter().position(|(p, _)| *p == num.prefix);
            let format_idx = inspector::NUMBER_FORMATS.iter().position(|(f, _)| *f == num.format);
            self.prefix_select.update(cx, |s, cx| s.set_selected_index(prefix_idx, cx));
            self.number_format_select.update(cx, |s, cx| s.set_selected_index(format_idx, cx));
        }
        if let Some((rows, columns)) = table {
            self.table_rows_spin.update(cx, |s, cx| s.set_value(rows as f64, window, cx));
            self.table_cols_spin.update(cx, |s, cx| s.set_value(columns as f64, window, cx));
        }
        if let Some(kind) = figure {
            let kind_idx = inspector::FIGURE_KINDS.iter().position(|(k, _)| *k == kind);
            self.figure_kind_select.update(cx, |s, cx| s.set_selected_index(kind_idx, cx));
        }

        // 8. Document Margins
        let m = self.document.page_setup.margins;
        self.margin_top_spin
            .update(cx, |s, cx| s.set_value(f64::from(m.top_pt), window, cx));
        self.margin_bottom_spin
            .update(cx, |s, cx| s.set_value(f64::from(m.bottom_pt), window, cx));
        self.margin_side_spin
            .update(cx, |s, cx| s.set_value(f64::from(m.left_pt), window, cx));
    }

    fn set_caret(&mut self, pos: DocPos, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_target = EditTarget::Body;
        self.sel_anchor = pos;
        self.sel_head = pos;
        self.pending_format = None;
        self.preferred_x = None;
        self.marked_range = None;

        self.sync_selected_style_and_widgets(window, cx);
    }

    /// Keyboard caret navigation: ends any typing undo run and keeps the caret in view.
    fn move_cursor_to(
        &mut self,
        pos: DocPos,
        extend_selection: bool,
        keep_preferred_x: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history.seal();
        self.caret_reveal = CaretReveal::Pending;
        self.edit_target = EditTarget::Body;
        if extend_selection {
            self.sel_head = pos;
        } else {
            self.sel_anchor = pos;
            self.sel_head = pos;
        }
        self.pending_format = None;
        self.preferred_x = keep_preferred_x;
        self.marked_range = None;

        self.sync_selected_style_and_widgets(window, cx);
    }

    fn clamp_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.blocks.is_empty() {
            self.sel_anchor = DocPos::default();
            self.sel_head = DocPos::default();
            return;
        }
        let max_idx = self.document.blocks.len() - 1;
        let clamp = |p: DocPos| {
            let idx = p.block_idx.min(max_idx);
            match &self.document.blocks[idx].kind {
                BlockKind::Table(tbl) => {
                    let c = p.cell_idx.min(tbl.cell_count().saturating_sub(1));
                    let len = tbl.cell_text(c).len();
                    DocPos::cell(idx, c, p.offset.min(len))
                }
                _ => {
                    let len = self.document.blocks[idx].plain_text().len();
                    DocPos::at(idx, p.offset.min(len))
                }
            }
        };
        self.sel_anchor = clamp(self.sel_anchor);
        self.sel_head = clamp(self.sel_head);
        self.pending_format = None;
        self.sync_selected_style_and_widgets(window, cx);
    }

    /// One layout transition, applied on width change: entering Compact shuts both docked panels
    /// (their bar toggles still open them by hand); leaving it changes nothing by itself. Staying
    /// in the same mode is a no-op, so a panel the user opened on a phone stays open while resizing.
    fn apply_layout_transition(&mut self, mode: LayoutMode) {
        if mode == self.layout_mode {
            return;
        }
        self.layout_mode = mode;
        if !mode.panels_open_by_default() {
            self.navigator = Dock::Shut(self.navigator.view());
            self.inspector = Dock::Shut(self.inspector.view());
        }
    }

    /// The desk the docked panels leave at `viewport_w`, as (left edge, free width) in
    /// inner-shell coordinates — floating glass clamps itself inside this band, never under
    /// either panel (0 for a shut panel, the capped width for an open one).
    pub(crate) fn desk_edges(&self, viewport_w: f32) -> (f32, f32) {
        let mode = LayoutMode::from_width(viewport_w);
        let nav = match self.navigator.shown() {
            Some(_) if mode.bar_overflow() => Grid::NAV_W.min((viewport_w * 0.6).max(Grid::U * 30.)),
            Some(_) => Grid::NAV_W,
            None => 0.,
        };
        let insp_cap = if mode.bar_overflow() { (viewport_w * 0.85).max(Grid::INSPECTOR_MIN_W) } else { f32::MAX };
        let insp = if self.inspector.shown().is_some() { self.inspector_width.min(insp_cap) } else { 0. };
        (nav, viewport_w - nav - insp)
    }

    /// The free desk width alone (see [`EditorShell::desk_edges`]).
    pub(crate) fn free_desk_w(&self, viewport_w: f32) -> f32 {
        self.desk_edges(viewport_w).1
    }

    fn band_text(&self, slot: BandSlot) -> &str {
        let hf = &self.document.header_footer;
        match slot {
            BandSlot::HeaderLeft => &hf.header.left,
            BandSlot::HeaderCenter => &hf.header.center,
            BandSlot::HeaderRight => &hf.header.right,
            BandSlot::FooterLeft => &hf.footer.left,
            BandSlot::FooterCenter => &hf.footer.center,
            BandSlot::FooterRight => &hf.footer.right,
        }
    }

    /// Moves band editing to the next (`forward`) or previous column of the same band.
    fn band_step(&mut self, page_idx: usize, slot: BandSlot, forward: bool, cx: &mut Context<Self>) {
        let next_slot = if forward { slot.next_in_band() } else { slot.prev_in_band() };
        self.edit_target = EditTarget::Band { page_idx, slot: next_slot };
        self.band_caret = self.band_text(next_slot).len();
        cx.notify();
    }

    /// The shared typing/IME edit: replaces `range_utf16` of the active text unit (else the marked
    /// composition, else the selection, else the caret) with `new_text` as part of a typing run.
    /// Returns the UTF-8 range `new_text` now occupies; for the body, `sel_head` is left in that unit.
    fn replace_active_text(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let marked = self.marked_range.clone();
        if let EditTarget::Band { slot, .. } = self.edit_target {
            let text = self.band_text(slot).to_string();
            let caret = text.floor_char_boundary(self.band_caret.min(text.len()));
            // Clamp like the body path does in core: a stale marked range (text shortened by an
            // undo) must degrade to the clamped span, never panic in `replace_range`.
            let raw = range_utf16
                .map(|u| utf16_range_to_utf8(&text, u))
                .or(marked)
                .unwrap_or(caret..caret);
            let start = text.floor_char_boundary(raw.start.min(text.len()));
            let end = text.floor_char_boundary(raw.end.min(text.len()).max(start));
            let range = start..end;
            self.edit(EditGroup::Typing, cx, |d| {
                band_text_mut(d, slot).replace_range(range.clone(), new_text);
            });
            return range.start..range.start + new_text.len();
        }
        let format = self.pending_format.clone();
        let (start, end) = self.ordered_selection();
        let head = self.sel_head;
        let (at, caret) = self.edit(EditGroup::Typing, cx, |d| {
            let pos = if range_utf16.is_none() && marked.is_none() && start < end {
                d.delete_doc_range(start, end)
            } else {
                head
            };
            let text = d.blocks.get(pos.block_idx).map(|b| b.cell_text(pos.cell_idx)).unwrap_or_default();
            let range = range_utf16
                .map(|r| utf16_range_to_utf8(&text, r))
                .or(marked)
                .unwrap_or(pos.offset..pos.offset);
            let at = DocPos { offset: range.start, ..pos };
            (at, d.replace_in_unit(at, range, new_text, format))
        });
        self.sel_head = at;
        at.offset..caret.offset
    }

    /// Whether the header/footer band owns the keyboard and clipboard right now.
    fn editing_band(&self) -> bool {
        matches!(self.edit_target, EditTarget::Band { .. })
    }

    /// Whether one of the shell's own text fields (document title, find, replace) has focus:
    /// document-level shortcuts (Select All, paste, undo...) must not fire into the body then.
    fn in_text_field(&self, window: &mut Window, cx: &App) -> bool {
        let Some(focused) = window.focused(cx) else {
            return false;
        };
        // Every text field the shell owns, not just the three the bar shows: a field the user is
        // typing in must keep Select All / clipboard keys for itself (the tags and vault fields
        // would otherwise also rewrite the document behind them).
        [
            &self.title_field,
            &self.find_field,
            &self.replace_field,
            &self.vault_query_field,
            &self.tags_field,
            &self.folder_field,
        ]
        .iter()
        .any(|field| field.read(cx).focus_handle(cx) == focused)
    }

    /// The band cell's bounds, column and alignment for `slot` on `page_idx` (mirrors the paint
    /// geometry in `editor::paint_band_cells`).
    fn band_cell(&self, page_idx: usize, slot: BandSlot) -> Option<(Bounds<Pixels>, usize, TextAlign)> {
        let page = self.doc_layout.pages.get(page_idx)?;
        let (col, align) = match slot {
            BandSlot::HeaderLeft | BandSlot::FooterLeft => (0, TextAlign::Left),
            BandSlot::HeaderCenter | BandSlot::FooterCenter => (1, TextAlign::Center),
            BandSlot::HeaderRight | BandSlot::FooterRight => (2, TextAlign::Right),
        };
        let cell = match slot {
            BandSlot::HeaderLeft | BandSlot::HeaderCenter | BandSlot::HeaderRight => page.header_cells[col],
            BandSlot::FooterLeft | BandSlot::FooterCenter | BandSlot::FooterRight => page.footer_cells[col],
        };
        Some((cell, col, align))
    }

    /// Shapes `text` as the band paint does (12.5px sans at the layout scale).
    fn shaped_band_line(&self, text: &str, window: &mut Window) -> std::sync::Arc<parallax::gpui::ShapedLine> {
        let font_size = px((12.5 * self.doc_layout.scale).max(9.0));
        let runs = if text.is_empty() {
            Vec::new()
        } else {
            vec![parallax::gpui::TextRun {
                len: text.len(),
                font: parallax::gpui::Font {
                    family: self.fonts.sans.clone(),
                    weight: GpuiFontWeight::NORMAL,
                    style: Default::default(),
                    ..Default::default()
                },
                color: rgb(ChromeColors::PAPER_INK2).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        std::sync::Arc::new(window.text_system().shape_line(SharedString::from(text.to_string()), font_size, &runs, None))
    }

    /// Where band text starts inside its cell, and the inner width (the paint's geometry).
    fn band_base_x(cell: Bounds<Pixels>, align: TextAlign, line_width: Pixels) -> Pixels {
        let inner_x = cell.origin.x + px(4.);
        let inner_w = (cell.size.width - px(8.)).max(px(10.));
        match align {
            TextAlign::Left | TextAlign::Justify => inner_x,
            TextAlign::Center => inner_x + (inner_w - line_width) * 0.5,
            TextAlign::Right => inner_x + (inner_w - line_width),
        }
    }

    /// The byte offset in the band cell nearest `point` (where a click puts the caret).
    fn band_offset_for_point(&self, page_idx: usize, slot: BandSlot, point: Point<Pixels>, window: &mut Window) -> usize {
        let text = self.band_text(slot).to_string();
        let Some((cell, _, align)) = self.band_cell(page_idx, slot) else {
            return text.len();
        };
        let line = self.shaped_band_line(&text, window);
        let base_x = Self::band_base_x(cell, align, line.width);
        let idx = line.closest_index_for_x(point.x - base_x).min(text.len());
        text.floor_char_boundary(idx)
    }

    /// The caret rect for byte `offset` in a band cell (the IME candidate window anchors here).
    fn band_caret_bounds(
        &self,
        page_idx: usize,
        slot: BandSlot,
        offset: usize,
        window: &mut Window,
    ) -> Option<Bounds<Pixels>> {
        let (cell, _, align) = self.band_cell(page_idx, slot)?;
        let text = self.band_text(slot).to_string();
        let line = self.shaped_band_line(&text, window);
        let lh = px((12.5 * self.doc_layout.scale).max(9.0) * 1.3);
        let base_x = Self::band_base_x(cell, align, line.width);
        let x = base_x + line.x_for_index(text.floor_char_boundary(offset.min(text.len())));
        let y = cell.origin.y + (cell.size.height - lh) * 0.5;
        Some(Bounds::new(point(x, y), size(px(2.), lh)))
    }

    fn active_unit_text(&self) -> String {
        match self.edit_target {
            EditTarget::Band { slot, .. } => self.band_text(slot).to_string(),
            EditTarget::Body => self
                .document
                .blocks
                .get(self.sel_head.block_idx)
                .map(|b| b.cell_text(self.sel_head.cell_idx))
                .unwrap_or_default(),
        }
    }

    fn handle_canvas_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let open_link = event.modifiers.platform || event.modifiers.control;
        self.handle_canvas_point_down(event.position, event.click_count, event.modifiers.shift, open_link, window, cx);
    }

    /// A touch tap places the caret exactly where a click does (one click, no shift), but does
    /// not stop propagation: the finger's drag must still scroll the canvas.
    fn handle_canvas_touch_down(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_canvas_point_down(position, 1, false, false, window, cx);
    }

    fn handle_canvas_point_down(
        &mut self,
        position: Point<Pixels>,
        click_count: usize,
        extend_selection: bool,
        open_link: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history.seal();
        window.focus(&self.doc_focus, cx);

        // 1. Check if click landed in a 3-column Header or Footer cell on any page
        self.marked_range = None;
        if let Some((page_idx, slot)) = self.doc_layout.band_slot_for_point(position) {
            self.edit_target = EditTarget::Band { page_idx, slot };
            // The caret lands where the click fell in the cell, not always at its end.
            self.band_caret = self.band_offset_for_point(page_idx, slot, position, window);
            self.is_dragging = false;

            cx.notify();
            return;
        }

        // 2. Otherwise map seamlessly onto the continuous body layout
        self.edit_target = EditTarget::Body;
        let pos = self.doc_layout.pos_for_point(position);
        // Cmd/Ctrl+click on a link opens it in the browser; the caret stays where it was.
        if open_link
            && let Some(url) = self.document.link_at(pos)
        {
            cx.open_url(&url);
            return;
        }
        // Clicking a contents line jumps to its heading, like the Navigator outline.
        if let Some(BlockKind::TableOfContents(toc)) = self.document.blocks.get(pos.block_idx).map(|b| b.kind.clone())
            && let Some(target) = self.toc_entry_block_at(&toc, pos.offset)
        {
            self.set_caret(DocPos::at(target, 0), window, cx);
            self.caret_reveal = CaretReveal::Pending;
            return;
        }
        self.pending_format = None;
        self.preferred_x = None;


        if click_count >= 3 {
            let text = self
                .document
                .blocks
                .get(pos.block_idx)
                .map(|b| b.cell_text(pos.cell_idx))
                .unwrap_or_default();
            self.sel_anchor = DocPos::cell(pos.block_idx, pos.cell_idx, 0);
            self.sel_head = DocPos::cell(pos.block_idx, pos.cell_idx, text.len());
            self.is_dragging = false;
        } else if click_count == 2 {
            let text = self
                .document
                .blocks
                .get(pos.block_idx)
                .map(|b| b.cell_text(pos.cell_idx))
                .unwrap_or_default();
            let range = word_range_at(&text, pos.offset);
            self.sel_anchor = DocPos::cell(pos.block_idx, pos.cell_idx, range.start);
            self.sel_head = DocPos::cell(pos.block_idx, pos.cell_idx, range.end);
            self.is_dragging = false;
        } else if extend_selection {
            self.sel_head = pos;
            self.is_dragging = true;
        } else {
            self.sel_anchor = pos;
            self.sel_head = pos;
            self.is_dragging = true;
        }
        self.sync_selected_style_and_widgets(window, cx);
        cx.notify();
    }

    /// Ends a held drag: a text selection stops following the pointer, and the seam settles back inside
    /// its limits.
    fn release_drag(&mut self, cx: &mut Context<Self>) {
        // A released pointer ends any continuous control's adjust run (a slider drag), so the
        // next drag is a new undo step rather than joining this one.
        self.history.seal();
        self.is_dragging = false;
        if matches!(self.seam_state, InspectorSeamState::Dragging { .. }) {
            self.seam_state = InspectorSeamState::Idle;
            self.inspector_width = self.inspector_width.clamp(Grid::INSPECTOR_MIN_W, Grid::INSPECTOR_MAX_W);
            cx.notify();
        }
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {

        // The held seam follows the pointer 1:1, and a fraction of the overshoot past its limits.
        if let InspectorSeamState::Dragging { start_x, start_width } = self.seam_state {
            let raw_w = start_width + (start_x - event.position.x.as_f32());
            let banded = rubber(raw_w, Grid::INSPECTOR_MIN_W, Grid::INSPECTOR_MAX_W);
            self.inspector_width = banded;
            self.inspector_width_anim = Implicit::new(banded);
            cx.notify();
            return;
        }

        let hovered = self.doc_layout.band_slot_for_point(event.position);
        let mut needs_redraw = false;
        if hovered != self.hovered_band {
            self.hovered_band = hovered;
            needs_redraw = true;
        }

        if self.is_dragging && self.edit_target == EditTarget::Body {
            self.sel_head = self.doc_layout.pos_for_point(event.position);
            self.pending_format = None;
            self.sync_selected_style_and_widgets(window, cx);
            needs_redraw = true;
        }

        if needs_redraw {
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Handle 3-column Header/Footer inline editing first
        if let EditTarget::Band { page_idx, slot } = self.edit_target {
            self.handle_band_key_down(page_idx, slot, event, window, cx);
            return;
        }
        if self.document.blocks.is_empty() {
            return;
        }

        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        // Cmd/Ctrl letter shortcuts (`Ctrl+B`, `Ctrl+Z`, ...) dispatch to Actions instead.
        if (mods.control || mods.platform)
            && !matches!(key, "left" | "right" | "home" | "end" | "backspace" | "delete" | "enter")
        {
            return;
        }
        let shift = mods.shift;
        let unit = if mods.control || mods.alt {
            DeleteUnit::Word
        } else {
            DeleteUnit::Char
        };
        let (start, end) = self.ordered_selection();
        let head = self.sel_head;
        let cur_idx = head.block_idx.min(self.document.blocks.len() - 1);
        let cur_cell = head.cell_idx;
        let cur_text = self.document.blocks[cur_idx].cell_text(cur_cell);
        let is_code = matches!(self.document.blocks[cur_idx].kind, BlockKind::Code(_));
        let table_dims = match &self.document.blocks[cur_idx].kind {
            BlockKind::Table(tbl) => Some((tbl.rows, tbl.cols)),
            _ => None,
        };
        let step = |text: &str, offset: usize, forward: bool| match (unit, forward) {
            (DeleteUnit::Char, false) => prev_char_boundary(text, offset),
            (DeleteUnit::Word, false) => prev_word_boundary(text, offset),
            (DeleteUnit::Char, true) => next_char_boundary(text, offset),
            (DeleteUnit::Word, true) => next_word_boundary(text, offset),
        };

        match key {
            "left" => {
                let target = if !shift && start < end {
                    start
                } else if head.offset > 0 {
                    DocPos::cell(cur_idx, cur_cell, step(&cur_text, head.offset, false))
                } else if table_dims.is_some() && cur_cell > 0 {
                    let prev = cur_cell - 1;
                    DocPos::cell(cur_idx, prev, self.document.blocks[cur_idx].cell_text(prev).len())
                } else if cur_idx > 0 {
                    self.document.end_pos(cur_idx - 1)
                } else {
                    head
                };
                self.move_cursor_to(target, shift, None, window, cx);
            }
            "right" => {
                let target = if !shift && start < end {
                    end
                } else if head.offset < cur_text.len() {
                    DocPos::cell(cur_idx, cur_cell, step(&cur_text, head.offset, true))
                } else if table_dims.is_some_and(|(rows, cols)| cur_cell + 1 < rows * cols) {
                    DocPos::cell(cur_idx, cur_cell + 1, 0)
                } else if cur_idx + 1 < self.document.blocks.len() {
                    DocPos::at(cur_idx + 1, 0)
                } else {
                    head
                };
                self.move_cursor_to(target, shift, None, window, cx);
            }
            "home" | "end" => {
                let doc_edge = mods.control || mods.platform;
                self.nav_line_edge(key == "end", doc_edge, shift, window, cx);
            }
            "up" | "down" => {
                self.nav_vertical(if key == "up" { -1 } else { 1 }, shift, window, cx);
            }
            "enter" => {
                let is_checklist = matches!(self.document.blocks[cur_idx].kind, BlockKind::Checklist(_));
                if is_checklist && (mods.control || mods.platform) {
                    self.toggle_checklist_at_caret(cx);
                } else if is_checklist {
                    let caret = self.edit(EditGroup::Discrete, cx, |d| {
                        let pos = if start < end { d.delete_doc_range(start, end) } else { start };
                        let id = d.blocks[pos.block_idx].id;
                        let _ = id;
                        d.split_checklist_at(pos).unwrap_or(pos)
                    });
                    self.set_caret(caret, window, cx);
                } else if let Some((rows, cols)) = table_dims
                    && cur_cell / cols + 1 < rows
                {
                    self.move_cursor_to(DocPos::cell(cur_idx, cur_cell + cols, 0), false, None, window, cx);
                } else {
                    let caret = self.edit(EditGroup::Discrete, cx, |d| {
                        let pos = if start < end { d.delete_doc_range(start, end) } else { start };
                        let id = d.blocks[pos.block_idx].id;
                        if table_dims.is_some() {
                            return d
                                .insert_next_block_after(id)
                                .map_or(pos, |_| DocPos::at(pos.block_idx + 1, 0));
                        }
                        // Shift+Enter (and Enter in a code block) is a soft break: a literal
                        // newline inside the same block, never the paste path's block split.
                        if shift || is_code {
                            return d.replace_in_unit(pos, pos.offset..pos.offset, "\n", None);
                        }
                        match d.split_block_at(id, pos.offset) {
                            // An empty list item exits the list in place.
                            Ok(res) if res == id => DocPos::at(pos.block_idx, 0),
                            Ok(_) => DocPos::at(pos.block_idx + 1, 0),
                            Err(_) => pos,
                        }
                    });
                    self.set_caret(caret, window, cx);
                }
            }
            "backspace" => {
                let caret = self.edit(EditGroup::Deleting, cx, |d| d.delete_backward(start, end, unit));
                self.set_caret(caret, window, cx);
            }
            "delete" => {
                let caret = self.edit(EditGroup::Deleting, cx, |d| d.delete_forward(start, end, unit));
                self.set_caret(caret, window, cx);
            }
            "escape" if !matches!(self.find, FindState::Closed) => {
                self.close_find(window, cx);
            }
            "tab" => self.handle_tab(shift, window, cx),
            _ => return,
        }
        cx.stop_propagation();
        self.caret_reveal = CaretReveal::Pending;
        cx.notify();
    }

    fn handle_band_key_down(
        &mut self,
        page_idx: usize,
        slot: BandSlot,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
            return;
        }
        let len = self.band_text(slot).len();
        self.band_caret = self.band_caret.min(len);

        match event.keystroke.key.as_str() {
            "escape" | "enter" => {
                cx.stop_propagation();
                self.edit_target = EditTarget::Body;
                cx.notify();
            }
            "tab" => {
                cx.stop_propagation();
                self.band_step(page_idx, slot, !event.keystroke.modifiers.shift, cx);
            }
            "left" => {
                cx.stop_propagation();
                let text = self.band_text(slot).to_string();
                self.band_caret = prev_char_boundary(&text, self.band_caret);
                cx.notify();
            }
            "right" => {
                cx.stop_propagation();
                let text = self.band_text(slot).to_string();
                self.band_caret = next_char_boundary(&text, self.band_caret);
                cx.notify();
            }
            "home" => {
                cx.stop_propagation();
                self.band_caret = 0;
                cx.notify();
            }
            "end" => {
                cx.stop_propagation();
                self.band_caret = len;
                cx.notify();
            }
            "backspace" | "delete" => {
                cx.stop_propagation();
                let cur = self.band_caret;
                let text = self.band_text(slot);
                let range = if event.keystroke.key == "backspace" {
                    prev_char_boundary(text, cur)..cur
                } else {
                    cur..next_char_boundary(text, cur)
                };
                self.band_caret = range.start;
                self.edit(EditGroup::Deleting, cx, |d| {
                    band_text_mut(d, slot).replace_range(range, "");
                });
            }
            "down" | "up" => {
                cx.stop_propagation();
                // Leave the band into the body on the same page: Down from a header lands at the
                // page's first body row, Up from a footer at its last — not at whatever unrelated
                // body caret was left behind.
                self.edit_target = EditTarget::Body;
                let downward = event.keystroke.key == "down";
                let row = if downward {
                    self.doc_layout.rows.iter().find(|r| r.page_idx == page_idx)
                } else {
                    self.doc_layout.rows.iter().rev().find(|r| r.page_idx == page_idx)
                };
                if let Some(row) = row {
                    let pos = if downward { row.doc_start } else { row.doc_end };
                    self.set_caret(pos, window, cx);
                }
                self.caret_reveal = CaretReveal::Pending;
                cx.notify();
            }
            _ => {}
        }
    }

    fn nav_vertical(&mut self, dir: i32, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.edit_target, EditTarget::Band { .. }) {
            self.edit_target = EditTarget::Body;
            cx.notify();
            return;
        }
        if self.document.blocks.is_empty() {
            return;
        }
        let (next_pos, target_x) =
            self.doc_layout.move_vertical(self.sel_head, dir, self.preferred_x);
        self.move_cursor_to(next_pos, shift, Some(target_x), window, cx);
        cx.notify();
    }

    fn nav_line_edge(
        &mut self,
        to_end: bool,
        doc_edge: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let EditTarget::Band { slot, .. } = self.edit_target {
            self.band_caret = if to_end { self.band_text(slot).len() } else { 0 };
            cx.notify();
            return;
        }
        if self.document.blocks.is_empty() {
            return;
        }
        let target = if doc_edge {
            if to_end {
                self.document.end_pos(self.document.blocks.len() - 1)
            } else {
                DocPos::default()
            }
        } else {
            let (s, e) = self.doc_layout.visual_line_endpoints(self.sel_head);
            if to_end { e } else { s }
        };
        self.move_cursor_to(target, shift, None, window, cx);
        cx.notify();
    }

    /// Tab in the editor: step a table cell (adding a row at the end), indent/outdent a list item,
    /// or insert four spaces in running text. `shift` reverses the step/indent.
    fn handle_tab(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let EditTarget::Band { page_idx, slot } = self.edit_target {
            self.band_step(page_idx, slot, !shift, cx);
            return;
        }
        if self.document.blocks.is_empty() {
            return;
        }
        let head = self.sel_head;
        let cur_idx = head.block_idx.min(self.document.blocks.len() - 1);
        let cur_cell = head.cell_idx;
        let (start, end) = self.ordered_selection();
        let table_dims = match &self.document.blocks[cur_idx].kind {
            BlockKind::Table(tbl) => Some((tbl.rows, tbl.cols)),
            _ => None,
        };
        if let Some((rows, cols)) = table_dims {
            let total = rows * cols;
            if shift {
                if cur_cell > 0 {
                    let prev = cur_cell - 1;
                    let len = self.document.blocks[cur_idx].cell_text(prev).len();
                    self.move_cursor_to(DocPos::cell(cur_idx, prev, len), false, None, window, cx);
                }
            } else if cur_cell + 1 < total {
                let next = cur_cell + 1;
                let len = self.document.blocks[cur_idx].cell_text(next).len();
                self.move_cursor_to(DocPos::cell(cur_idx, next, len), false, None, window, cx);
            } else {
                // Tab on the final cell appends a new row.
                self.mutate_active_table(cx, |t| t.add_row());
                self.set_caret(DocPos::cell(cur_idx, total, 0), window, cx);
            }
        } else if shift
            || (self.document.effective_list_kind(cur_idx) != ListKind::None && start.offset == 0)
        {
            self.adjust_paragraph_indent(if shift { -1 } else { 1 }, window, cx);
        } else {
            let caret = self.edit(EditGroup::Typing, cx, |d| {
                let pos = if start < end { d.delete_doc_range(start, end) } else { start };
                d.insert_plain_text(pos, "    ")
            });
            self.set_caret(caret, window, cx);
        }
        self.caret_reveal = CaretReveal::Pending;
    }

    // ── Formatting & Style Operations ──────────────────────────────────────────

    /// Applies a character-format change to the selection, or to the pending typing format at a
    /// collapsed caret (so `Ctrl+B` never bolds a whole paragraph).
    pub(crate) fn apply_char_format(
        &mut self,
        group: EditGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl Fn(&mut TextFormat),
    ) {
        // Formatting keys in a band cell must not set pending body formatting behind it.
        if self.editing_band() {
            return;
        }
        let (start, end) = self.ordered_selection();
        if start < end {
            self.edit(group, cx, |d| d.mutate_format_doc_range(start, end, &change));
        } else {
            let mut fmt = self.effective_typing_format();
            change(&mut fmt);
            self.pending_format = Some(fmt);
        }
        window.focus(&self.doc_focus, cx);
        self.sync_inspector_widgets(window, cx);
        cx.notify();
    }

    pub(crate) fn toggle_format_on_active(
        &mut self,
        flag: FormatFlag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            // One decision for the whole selection: bold everything unless it is all bold already.
            let target = !self.document.range_has_flag(start, end, flag);
            self.apply_char_format(EditGroup::Discrete, window, cx, |f| f.set(flag, target));
        } else {
            self.apply_char_format(EditGroup::Discrete, window, cx, |f| f.toggle(flag));
        }
    }

    fn apply_font_family_choice(
        &mut self,
        family_key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            self.apply_char_format(EditGroup::Discrete, window, cx, |f| {
                f.font_family = Some(family_key.clone());
            });
        } else {
            let id = self.selected_style.clone();
            self.mutate_style(&id, window, cx, |def| def.font_family = family_key);
        }
    }

    /// The weight select: the selection's bold where text is selected, else the paragraph style's weight.
    fn apply_font_weight_choice(&mut self, weight: FontWeight, window: &mut Window, cx: &mut Context<Self>) {
        let (start, end) = self.ordered_selection();
        if start < end {
            let bold = matches!(weight, FontWeight::Bold | FontWeight::SemiBold);
            self.apply_char_format(EditGroup::Discrete, window, cx, |f| f.set(FormatFlag::Bold, bold));
        } else {
            let id = self.selected_style.clone();
            self.mutate_style(&id, window, cx, |def| def.font_weight = weight);
        }
    }

    pub(crate) fn clear_character_overrides(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_char_format(EditGroup::Discrete, window, cx, |f| *f = TextFormat::default());
    }

    pub(crate) fn redefine_style_from_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fmt = self.effective_typing_format();
        let id = self.selected_style.clone();
        self.mutate_style(&id, window, cx, |def| {
            if let Some(f) = fmt.font_family.clone() {
                def.font_family = f;
            }
            if let Some(c) = fmt.text_rgb {
                def.text_rgb = c;
            }
            if fmt.has(FormatFlag::Bold) {
                def.font_weight = FontWeight::Bold;
            }
            if fmt.has(FormatFlag::Italic) {
                def.italic = true;
            }
        });
        self.note("Updated style from selection", cx);
    }

    /// Applies `change` to every block the selection touches, as one undo step.
    fn edit_selected_blocks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl Fn(&mut BlockKind),
    ) {
        let (start, end) = self.ordered_selection();
        self.edit(EditGroup::Discrete, cx, |d| {
            let last = d.blocks.len().saturating_sub(1);
            for block in d.blocks.iter_mut().take(end.block_idx.min(last) + 1).skip(start.block_idx) {
                change(&mut block.kind);
            }
        });
        window.focus(&self.doc_focus, cx);
        self.sync_inspector_widgets(window, cx);
        cx.notify();
    }

    pub(crate) fn apply_paragraph_align(
        &mut self,
        align: TextAlign,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_selected_blocks(window, cx, |kind| match kind {
            BlockKind::Paragraph { align_override, .. } => *align_override = Some(align),
            BlockKind::Image(img) => img.align = align,
            _ => {}
        });
    }

    pub(crate) fn adjust_paragraph_indent(
        &mut self,
        delta: i8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_selected_blocks(window, cx, |kind| {
            if let BlockKind::Paragraph { indent_level, .. } = kind {
                *indent_level = indent_level.saturating_add_signed(delta).min(6);
            }
        });
    }

    pub fn apply_list_kind(
        &mut self,
        kind: ListKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_selected_blocks(window, cx, |block| {
            if let BlockKind::Paragraph { list_override, .. } = block {
                *list_override = Some(kind);
            }
        });
    }

    pub(crate) fn select_and_apply_style(
        &mut self,
        id: StyleId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing_band() {
            return;
        }
        self.selected_style = id.clone();
        let (start, end) = self.ordered_selection();
        self.edit(EditGroup::Discrete, cx, |d| {
            let ids: Vec<_> = d.blocks.iter().take(end.block_idx + 1).skip(start.block_idx).map(|b| b.id).collect();
            for block_id in ids {
                let _ = d.set_block_style(block_id, id.clone());
            }
        });
        window.focus(&self.doc_focus, cx);
        self.sync_inspector_widgets(window, cx);
        cx.notify();
    }

    pub(crate) fn mutate_style(
        &mut self,
        id: &StyleId,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut StyleDef),
    ) {
        self.edit(EditGroup::Discrete, cx, |d| d.styles.get_mut(id).map(f));
        self.sync_inspector_widgets(window, cx);
        cx.notify();
    }

    pub(crate) fn create_custom_style_from_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        if self.last_style_created.is_some_and(|at| now.duration_since(at) < Duration::from_millis(700)) {
            return;
        }
        self.last_style_created = Some(now);
        let base = self.selected_style.clone();
        let next_num = self.document.styles.iter().filter(|s| !s.built_in).count() + 1;
        let name = format!("Custom Style {next_num}");
        // Creating and applying the style are one undo step: both mutations inside the single
        // `edit` (a direct mutation plus a second record left an orphan style after one Undo).
        let (start, end) = self.ordered_selection();
        let created = self.edit(EditGroup::Discrete, cx, |d| {
            let created = d.styles.create_custom(name, &base);
            if let Ok(id) = &created {
                let ids: Vec<_> = d
                    .blocks
                    .iter()
                    .take(end.block_idx + 1)
                    .skip(start.block_idx)
                    .map(|b| b.id)
                    .collect();
                for block_id in ids {
                    let _ = d.set_block_style(block_id, id.clone());
                }
            }
            created
        });
        if let Ok(new_id) = created {
            self.selected_style = new_id;
            self.note("Created custom style", cx);
            window.focus(&self.doc_focus, cx);
            self.sync_inspector_widgets(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn delete_selected_custom_style(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.selected_style.clone();
        if self.edit(EditGroup::Discrete, cx, |d| d.delete_style(&target)).is_ok() {
            self.selected_style = StyleId::new("body");
            self.sync_inspector_widgets(window, cx);
            self.note("Deleted custom style", cx);
        }
    }

    // ── Insertions & Rich Blocks ──────────────────────────────────────────────

    /// Inserts a block after the caret's block as one undo step and puts the caret in it
    /// (at `caret_cell` for tables, to skip a header row).
    fn insert_block_here(
        &mut self,
        style: &str,
        kind: BlockKind,
        caret_cell: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.sel_head.block_idx;
        let idx = self.edit(EditGroup::Discrete, cx, |d| {
            let style = StyleId::new(style);
            let style = if d.styles.get(&style).is_some() { style } else { StyleId::new("body") };
            let id = d.insert_block_after(cur, style, kind);
            d.blocks.iter().position(|b| b.id == id).unwrap_or(cur)
        });
        self.set_caret(DocPos::cell(idx, caret_cell, 0), window, cx);
        self.caret_reveal = CaretReveal::Pending;
        window.focus(&self.doc_focus, cx);
        cx.notify();
    }

    fn insert_page_break(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Mid-paragraph, a page break splits at the caret (the tail starts the next page, as in
        // Pages) instead of landing after the paragraph ends; at a block edge it inserts after.
        let head = self.sel_head;
        let mid_paragraph = self.document.blocks.get(head.block_idx).is_some_and(|b| {
            matches!(b.kind, BlockKind::Paragraph { .. })
                && head.offset > 0
                && head.offset < b.plain_text().len()
        });
        if mid_paragraph {
            let id = self.document.blocks[head.block_idx].id;
            let split_idx = self.edit(EditGroup::Discrete, cx, |d| {
                let new_id = d.split_block_at(id, head.offset).ok()?;
                if let Some(block) = d.blocks.iter_mut().find(|b| b.id == new_id)
                    && let BlockKind::Paragraph { page_break_before, .. } = &mut block.kind
                {
                    *page_break_before = true;
                }
                d.blocks.iter().position(|b| b.id == new_id)
            });
            if let Some(idx) = split_idx {
                self.set_caret(DocPos::at(idx, 0), window, cx);
                self.caret_reveal = CaretReveal::Pending;
                window.focus(&self.doc_focus, cx);
                cx.notify();
                return;
            }
        }
        let mut kind = BlockKind::paragraph("");
        if let BlockKind::Paragraph { page_break_before, .. } = &mut kind {
            *page_break_before = true;
        }
        self.insert_block_here("body", kind, 0, window, cx);
    }

    fn insert_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const COLS: usize = 4;
        let table = BlockKind::Table(TableBlock::new(4, COLS, true));
        self.insert_block_here("body", table, COLS, window, cx);
    }

    fn insert_code_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = BlockKind::Code(CodeBlock {
            language: "rust".to_string(),
            source: String::new(),
            show_line_numbers: true,
        });
        self.insert_block_here("code", code, 0, window, cx);
    }

    fn insert_divider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_block_here("body", BlockKind::Divider, 0, window, cx);
    }

    fn insert_callout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Registering the callout style and inserting the block are one undo step: both inside
        // the single `edit` below (the old mutate-then-record split left an orphan style).
        let cur = self.sel_head.block_idx;
        let idx = self.edit(EditGroup::Discrete, cx, |d| {
            if d.styles.get(&StyleId::new("callout")).is_none() {
                let mut def = StyleDef::body();
                def.id = StyleId::new("callout");
                def.name = "Callout".to_string();
                def.built_in = false;
                // `.tint`: a paper well, 10pt of inset.
                def.text_rgb = ChromeColors::PAPER_INK;
                def.decoration.background_rgb = Some(ChromeColors::PAPER_WELL);
                def.decoration.padding_pt = 10.0;
                def.next_style = Some(StyleId::new("body"));
                d.styles.upsert(def);
            }
            let id = d.insert_block_after(cur, StyleId::new("callout"), BlockKind::paragraph(""));
            d.blocks.iter().position(|b| b.id == id).unwrap_or(cur)
        });
        self.set_caret(DocPos::cell(idx, 0, 0), window, cx);
        self.caret_reveal = CaretReveal::Pending;
        window.focus(&self.doc_focus, cx);
        cx.notify();
    }

    fn insert_checklist(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = BlockKind::Checklist(ChecklistBlock {
            items: vec![ChecklistItem::new("First task", false), ChecklistItem::new("Second task", false)],
        });
        self.insert_block_here("body", list, 0, window, cx);
    }

    fn insert_math(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let math = BlockKind::Math(MathBlock { source: "e = mc^2".to_string(), display: true });
        self.insert_block_here("body", math, 0, window, cx);
    }

    fn insert_toc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_block_here("body", BlockKind::TableOfContents(Default::default()), 0, window, cx);
    }

    /// Ticks/unticks the checklist item holding the caret (Ctrl/Cmd+Enter and the inspector).
    pub(crate) fn toggle_checklist_at_caret(&mut self, cx: &mut Context<Self>) {
        let head = self.sel_head;
        let Some(block) = self.document.blocks.get(head.block_idx) else { return };
        let BlockKind::Checklist(list) = &block.kind else { return };
        let item = ChecklistBlock::item_at_offset(&list.items, head.offset);
        let id = block.id;
        self.edit(EditGroup::Discrete, cx, |d| {
            let _ = d.toggle_checklist_item(id, item);
        });
        cx.notify();
    }

    pub(crate) fn mutate_active_image(
        &mut self,
        group: EditGroup,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ImageBlock),
    ) {
        let idx = self.sel_head.block_idx;
        self.edit(group, cx, |d| {
            if let Some(BlockKind::Image(img)) = d.blocks.get_mut(idx).map(|b| &mut b.kind) {
                f(img);
            }
        });
    }

    /// One named version-history entry for the current document (Document panel button). Rapid
    /// repeats within a second write one snapshot, not a timeline of identical versions.
    pub fn save_snapshot_now(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            self.note("Local vault unavailable", cx);
            cx.notify();
            return;
        };
        let now = cx.background_executor().now();
        if self.last_snapshot.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1)) {
            return;
        }
        self.last_snapshot = Some(now);
        let count = vault.list_snapshot_headers(&self.document.id).map(|v| v.len()).unwrap_or(0);
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = format!("Snapshot {} — {}", count + 1, everyword_store::format_unix(secs));
        match vault.create_snapshot(&self.document, name.clone()) {
            Ok(_) => {
                self.mark_vault_cache_dirty();
                self.note(format!("Saved {name}"), cx);
            }
            Err(e) => self.note(format!("Could not save snapshot: {e}"), cx),
        }
    }

    /// Restores a snapshot as one undoable edit, keeping the vault revision of the live copy
    /// so the next save still passes the stale-copy check.
    pub(crate) fn restore_snapshot(&mut self, snapshot_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else { return };
        let Ok(snapshot) = vault.load_snapshot(&self.document.id, snapshot_id) else {
            self.note("Snapshot could not be loaded", cx);
            cx.notify();
            return;
        };
        let revision = self.document.saved_revision;
        let name = snapshot.name.clone();
        self.edit(EditGroup::Discrete, cx, |d| {
            let mut restored = snapshot.document.clone();
            restored.saved_revision = revision;
            *d = restored;
        });
        window.set_window_title(&self.document.title);
        self.sync_identity_fields(window, cx);
        self.set_caret(DocPos::default(), window, cx);
        self.note(format!("Restored {name}"), cx);
        cx.notify();
    }

    /// Opens a vault document in its own window (the Document panel browser's rows). A document
    /// already open in another window is not opened again: a burst of row clicks cannot stack
    /// ten windows of the same document (and ten autosavers racing one vault file).
    pub(crate) fn open_vault_document(&mut self, doc_id: &str, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else { return };
        let already_open = cx
            .try_global::<ShellRegistry>()
            .is_some_and(|registry| {
                registry.0.iter().filter_map(parallax::gpui::WeakEntity::upgrade).any(|shell| {
                    shell.read(cx).document.id == doc_id
                })
            });
        if already_open {
            self.note("That document is already open", cx);
            return;
        }
        match vault.load_document(doc_id) {
            Ok(saved) => {
                // A journal newer than the saved copy holds edits a crash interrupted:
                // reopen those, never silently discard them for the older saved revision.
                let doc = vault.recoverable_document(doc_id).ok().flatten().unwrap_or(saved);
                open_document_window(doc, Some(vault), None, |_, _, _| {}, cx);
            }
            Err(error) => self.note(format!("Could not open document: {error}"), cx),
        }
    }

    pub(crate) fn mutate_active_table(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TableBlock),
    ) {
        let idx = self.sel_head.block_idx;
        let cells = self.edit(EditGroup::Discrete, cx, |d| match d.blocks.get_mut(idx).map(|b| &mut b.kind) {
            Some(BlockKind::Table(tbl)) => {
                f(tbl);
                Some(tbl.cell_count())
            }
            _ => None,
        });
        if let Some(cells) = cells {
            self.sel_head.cell_idx = self.sel_head.cell_idx.min(cells.saturating_sub(1));
            self.sel_head.offset = self.sel_head.offset.min(self.document.blocks[idx].cell_text(self.sel_head.cell_idx).len());
            self.sel_anchor = self.sel_head;
        }
    }

    pub(crate) fn mutate_active_code(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut CodeBlock),
    ) {
        let idx = self.sel_head.block_idx;
        self.edit(EditGroup::Discrete, cx, |d| {
            if let Some(BlockKind::Code(code)) = d.blocks.get_mut(idx).map(|b| &mut b.kind) {
                f(code);
            }
        });
    }

    /// The Figure section's width slider: the figure keeps its proportions and never outgrows the page.
    pub(crate) fn resize_active_image(&mut self, width_pt: f32, cx: &mut Context<Self>) {
        let page = self.empty_page_budget();
        let idx = self.sel_head.block_idx;
        // Say why a drag is refused instead of snapping the knob back silently: for a tall
        // figure the blocker is its height at the smallest width, not the width being dragged.
        if let Some(BlockKind::Image(img)) = self.document.blocks.get(idx).map(|b| &b.kind) {
            let next_w = width_pt.clamp(inspector::FIGURE_MIN_W, page.available_width_pt);
            let next_h = next_w / img.intrinsic.aspect_ratio();
            if !matches!(check_image_fit(img.intrinsic, next_w, next_h, page), FitOutcome::Fits { .. }) {
                self.note(
                    "That figure is too tall for a page even at its narrowest — shrink it in the staging panel instead",
                    cx,
                );
            }
        }
        self.edit(EditGroup::Adjusting, cx, |d| {
            let Some(BlockKind::Image(img)) = d.blocks.get_mut(idx).map(|b| &mut b.kind) else {
                return;
            };
            let next_w = width_pt.clamp(inspector::FIGURE_MIN_W, page.available_width_pt);
            let next_h = next_w / img.intrinsic.aspect_ratio();
            if matches!(check_image_fit(img.intrinsic, next_w, next_h, page), FitOutcome::Fits { .. }) {
                img.display_width_pt = next_w.round();
                img.display_height_pt = next_h.round();
            }
        });
    }

    /// An empty page's body: what a figure placed at the top of a fresh page has.
    pub(crate) fn empty_page_budget(&self) -> SpaceBudget {
        SpaceBudget {
            available_width_pt: self.document.page_setup.content_width_pt(),
            remaining_height_pt: self.document.page_setup.content_height_pt(),
        }
    }

    /// The page (from 0) the caret is on.
    pub(crate) fn caret_page(&self) -> usize {
        let (row, _, _) = self.doc_layout.locate_caret(self.sel_head);
        self.doc_layout.rows.get(row).map_or(0, |r| r.page_idx)
    }

    /// Opens the figure sheet on `visual`, checked against the space left on the caret's page.
    /// Choosing the figure already staged is a no-op, so a repeated click never resets a size or
    /// crop the user has just adjusted.
    pub(crate) fn stage_figure(&mut self, visual: ImageVisualKind, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.image_staging,
            ImageStagingState::Staging { visual: staged, .. } if staged == visual
        ) {
            return;
        }
        let budget = self.doc_layout.remaining_page_space_pt(self.sel_head, &self.document);
        let caption = ImageVisualKind::ALL
            .iter()
            .find(|(k, _, _)| *k == visual)
            .map_or_else(String::new, |(_, label, _)| (*label).to_string());
        self.dispatch_image_staging(ImageStagingEvent::Open { visual, caption, budget }, window, cx);
    }

    pub fn dispatch_image_staging(
        &mut self,
        event: ImageStagingEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = window;
        self.image_staging = transition_image_staging(self.image_staging.clone(), event);
        cx.notify();
    }

    /// The figure sheet's Place: the figure goes after the caret's block (or to the top of the next
    /// page when it is too tall for this one), then flies there from its tile.
    pub(crate) fn commit_staged_image_with_flight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visual = match self.image_staging {
            ImageStagingState::Staging { visual, .. } => visual,
            ImageStagingState::Closed => return,
        };
        let from_bounds = self.anchors.staged_tile.get();
        if self.commit_staged_image(window, cx) && !cx.reduce_motion() {
            self.figure_flight = Some(FigureFlight::Flying {
                block_idx: self.sel_head.block_idx,
                visual,
                from_bounds,
                progress: Implicit::new(0.0),
            });
        }
    }

    /// Places the staged figure when it fits the space left on its page, or an empty page when it does
    /// not (the layout starts it on the next page). Returns whether it was placed.
    pub fn commit_staged_image(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ImageStagingState::Staging {
            visual, ref caption, intrinsic, width_pt, height_pt, align, ref fit,
            crop, ref asset_bytes, ref asset_format, ref asset_id, ..
        } = self.image_staging
        else {
            return false;
        };
        let to_next_page = matches!(fit, FitOutcome::NotEnoughSpace { .. });
        let figure = BlockKind::Image(ImageBlock {
            asset_id: if asset_id.is_empty() {
                format!("fig-{visual:?}").to_lowercase()
            } else {
                asset_id.clone()
            },
            alt_text: caption.clone(),
            intrinsic,
            display_width_pt: width_pt,
            display_height_pt: height_pt,
            visual,
            align,
            crop,
            page_break_before: to_next_page,
            asset_bytes: asset_bytes.clone(),
            asset_format: asset_format.clone(),
        });
        let event = match fit {
            FitOutcome::Fits { .. } => ImageStagingEvent::Commit,
            FitOutcome::NotEnoughSpace { .. } => ImageStagingEvent::CommitToNextPage { page: self.empty_page_budget() },
        };
        self.image_staging = transition_image_staging(self.image_staging.clone(), event);
        if self.image_staging != ImageStagingState::Closed {
            cx.notify();
            return false;
        }
        self.insert_block_here("body", figure, 0, window, cx);
        true
    }

    // ── Clipboard, Undo/Redo, Vault Persistence ───────────────────────────────

    fn copy_selection(&self, window: &mut Window, cx: &mut Context<Self>) {
        // In a header/footer cell or a text field the body selection is not the user's text:
        // copying it would silently put unrelated content on the clipboard.
        if self.editing_band() || self.in_text_field(window, cx) {
            return;
        }
        let (start, end) = self.ordered_selection();
        if start == end {
            return;
        }
        let text = self.document.extract_doc_range(start, end);
        if !text.is_empty() {
            // Park the typed payload beside the plain text (see RichClipboard): same-session
            // paste then restores styles, fonts and whole tables instead of bare characters.
            let blocks = self.document.extract_doc_blocks(start, end);
            cx.set_global(RichClipboard { text: text.clone(), blocks });
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_band() || self.in_text_field(window, cx) {
            return;
        }
        let (start, end) = self.ordered_selection();
        if start == end {
            return;
        }
        self.copy_selection(window, cx);
        let caret = self.edit(EditGroup::Discrete, cx, |d| d.delete_doc_range(start, end));
        self.set_caret(caret, window, cx);
    }

    fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.in_text_field(window, cx) {
            return;
        }
        let pasted_text = item.text();
        // Pasting while editing a header/footer cell goes into that cell (single-line), never
        // into the stale body selection behind it.
        if let EditTarget::Band { slot, .. } = self.edit_target {
            let Some(pasted) = pasted_text else { return };
            let text = self.band_text(slot).to_string();
            let caret = text.floor_char_boundary(self.band_caret.min(text.len()));
            let pasted: String = pasted.chars().filter(|c| *c != '\n' && *c != '\r').collect();
            self.band_caret = caret + pasted.len();
            self.edit(EditGroup::Typing, cx, |d| {
                band_text_mut(d, slot).replace_range(caret..caret, &pasted);
            });
            return;
        }
        // Clipboard images (screenshots, copy-image from a browser) insert as figures,
        // fitted to the page — never the current silent no-op.
        for entry in &item.entries {
            if let ClipboardEntry::Image(image) = entry {
                self.insert_clipboard_image(&image.bytes, window, cx);
                return;
            }
        }
        // Copied files: images become figures, a text file becomes its contents. (GPUI's
        // text() fallback would paste the file *paths* as literal text — never again.)
        for entry in &item.entries {
            if let ClipboardEntry::ExternalPaths(paths) = entry {
                self.insert_clipboard_paths(paths.paths(), window, cx);
                return;
            }
        }
        let Some(pasted) = pasted_text else {
            return;
        };
        let (start, end) = self.ordered_selection();
        // Same-session rich copy? The parked payload is keyed to this exact clipboard text,
        // so anything copied elsewhere since falls through to smart plain paste (TSV grid
        // fill in cells, line splits in paragraphs).
        let rich_blocks = cx
            .try_global::<RichClipboard>()
            .filter(|rich| rich.text == pasted)
            .map(|rich| rich.blocks.clone())
            .filter(|blocks| !blocks.is_empty());
        let caret = self.edit(EditGroup::Discrete, cx, |d| {
            let pos = if start < end { d.delete_doc_range(start, end) } else { start };
            match &rich_blocks {
                Some(blocks) => d.insert_blocks_at(pos, blocks.clone()),
                None => d.insert_paste_text(pos, &pasted),
            }
        });
        self.set_caret(caret, window, cx);
        self.caret_reveal = CaretReveal::Pending;
    }

    /// Inserts clipboard image bytes as a fitted figure after the caret's block.
    fn insert_clipboard_image(&mut self, bytes: &[u8], window: &mut Window, cx: &mut Context<Self>) {
        let Some((intrinsic, format)) = sniff_image(bytes) else {
            self.note("That image format is not supported", cx);
            return;
        };
        let (start, end) = self.ordered_selection();
        let (width, height) = intrinsic.scaled_to_fit(
            self.document.page_setup.content_width_pt(),
            (self.document.page_setup.content_height_pt() - 24.0).max(120.0),
        );
        let bytes = bytes.to_vec();
        let format = format.to_string();
        let caret = self.edit(EditGroup::Discrete, cx, |d| {
            let pos = if start < end { d.delete_doc_range(start, end) } else { start };
            let after = pos.block_idx.min(d.blocks.len().saturating_sub(1));
            d.insert_image_after(
                after,
                ImageBlock {
                    asset_id: format!("clipboard.{format}"),
                    alt_text: String::new(),
                    intrinsic,
                    display_width_pt: width.max(1.0),
                    display_height_pt: height.max(1.0),
                    visual: ImageVisualKind::External,
                    align: TextAlign::Left,
                    crop: Default::default(),
                    page_break_before: false,
                    asset_bytes: bytes,
                    asset_format: format,
                },
            );
            DocPos::at(after + 1, 0)
        });
        self.set_caret(caret, window, cx);
        self.caret_reveal = CaretReveal::Pending;
    }

    /// Pastes copied files: image files become figures in place, the first text file's
    /// contents paste as text.
    fn insert_clipboard_paths(&mut self, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let mut images: Vec<(Vec<u8>, String)> = Vec::new();
        let mut text: Option<String> = None;
        for path in paths {
            let Ok(bytes) = std::fs::read(path) else { continue };
            if let Some((_, format)) = sniff_image(&bytes) {
                images.push((bytes, format.to_string()));
            } else if text.is_none()
                && let Ok(contents) = String::from_utf8(bytes)
            {
                text = Some(contents);
            }
        }
        if images.is_empty() && text.is_none() {
            self.note("None of those files could be pasted", cx);
            return;
        }
        for (bytes, _) in &images {
            self.insert_clipboard_image(bytes, window, cx);
        }
        if let Some(contents) = text {
            let (start, end) = self.ordered_selection();
            let caret = self.edit(EditGroup::Discrete, cx, |d| {
                let pos = if start < end { d.delete_doc_range(start, end) } else { start };
                d.insert_paste_text(pos, &contents)
            });
            self.set_caret(caret, window, cx);
            self.caret_reveal = CaretReveal::Pending;
        }
    }

    /// Which heading a click at `offset` in the derived ToC text lands on: the entry
    /// whose rendered line contains that byte offset.
    fn toc_entry_block_at(&self, toc: &TocBlock, offset: usize) -> Option<usize> {
        let entries = self.document.toc_entries(toc, &|idx| {
            self.doc_layout.rows.iter().find(|r| r.block_idx == idx).map(|r| r.page_idx)
        });
        let mut cursor = 0usize;
        for entry in &entries {
            let line_len = entry.line(toc.show_page_numbers).len();
            if offset < cursor + line_len {
                return Some(entry.block_idx);
            }
            cursor += line_len + 1;
        }
        entries.last().map(|e| e.block_idx)
    }

    /// The link under the selection start (or caret), for Open/Copy/Remove.
    fn active_link(&self) -> Option<String> {
        let (start, _) = self.ordered_selection();
        self.document.link_at(start).or_else(|| self.document.link_at(self.sel_head))
    }

    fn open_link_at_caret(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.active_link() {
            cx.open_url(&url);
        }
    }

    fn copy_link_address(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.active_link() {
            cx.write_to_clipboard(ClipboardItem::new_string(url));
            self.note("Link address copied", cx);
        }
    }

    fn remove_link(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let (mut start, mut end) = self.ordered_selection();
        if start == end {
            let text = self
                .document
                .blocks
                .get(start.block_idx)
                .map(|b| b.cell_text(start.cell_idx))
                .unwrap_or_default();
            let range = word_range_at(&text, start.offset);
            start.offset = range.start;
            end.offset = range.end;
        }
        self.edit(EditGroup::Discrete, cx, |d| d.set_link_doc_range(start, end, None));
    }

    /// Add Link: the href is the selection itself when it reads as a URL, otherwise the
    /// clipboard's URL — copied first, per the note when neither is available.
    fn add_link(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let (start, end) = self.ordered_selection();
        if start == end {
            return;
        }
        let normalize = |text: &str| {
            let t = text.trim();
            if let Some(rest) = t.strip_prefix("www.") {
                format!("https://www.{rest}")
            } else {
                t.to_string()
            }
        };
        let selected = self.document.extract_doc_range(start, end);
        let from_clipboard = cx.read_from_clipboard().and_then(|i| i.text()).unwrap_or_default();
        let href = if everyword_core::looks_like_url(&selected) {
            Some(normalize(&selected))
        } else if everyword_core::looks_like_url(&from_clipboard) {
            Some(normalize(&from_clipboard))
        } else {
            None
        };
        match href {
            Some(href) => {
                self.edit(EditGroup::Discrete, cx, |d| d.set_link_doc_range(start, end, Some(href)));
            }
            None => self.note("Copy a URL first, then choose Add Link", cx),
        }
    }

    // ── Context menus (right-click / long-press everywhere) ───────────────────

    fn select_all_body(&mut self, cx: &mut Context<Self>) {
        if !self.document.blocks.is_empty() {
            self.edit_target = EditTarget::Body;
            self.sel_anchor = DocPos::default();
            self.sel_head = self.document.end_pos(self.document.blocks.len() - 1);
            cx.notify();
        }
    }

    /// The document canvas's menu, from the state at open time: selection actions when text is
    /// selected, Paste + Insert when it is not, Paste alone in a header/footer cell (bands have
    /// a caret, never a selection).
    fn canvas_context_items(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let view = cx.entity();
        let paste = !clipboard_has_content(cx);
        let item = |label: &'static str, disabled: bool, run: fn(&mut EditorShell, &mut Window, &mut Context<EditorShell>)| {
            let v = view.clone();
            MenuItem::new(label).disabled(disabled).on_select(move |window, cx| {
                v.update(cx, |this, cx| run(this, window, cx));
            })
        };
        if matches!(self.edit_target, EditTarget::Band { .. }) {
            return vec![item("Paste", paste, |s, w, cx| s.paste_clipboard(w, cx))];
        }
        let (start, end) = self.ordered_selection();
        if start < end {
            let mut items = vec![
                item("Cut", false, |s, w, cx| s.cut_selection(w, cx)),
                item("Copy", false, |s, w, cx| s.copy_selection(w, cx)),
                MenuItem::separator(),
            ];
            items.extend(format_context_items(&view, &self.effective_typing_format()));
            if self.active_link().is_some() {
                items.push(item("Open Link", false, |s, w, cx| s.open_link_at_caret(w, cx)));
                items.push(item("Copy Link Address", false, |s, w, cx| s.copy_link_address(w, cx)));
                items.push(item("Remove Link", false, |s, w, cx| s.remove_link(w, cx)));
            } else {
                items.push(item("Add Link…", false, |s, w, cx| s.add_link(w, cx)));
            }
            items.push(MenuItem::separator());
            items.push(item("Select All", false, |s, _, cx| s.select_all_body(cx)));
            return items;
        }
        let inserts: Vec<MenuItem> = INSERTS
            .iter()
            .map(|&(_, _, title, _, run)| {
                let v = view.clone();
                MenuItem::new(title).on_select(move |window, cx| {
                    v.update(cx, |this, cx| run(this, window, cx));
                })
            })
            .collect();
        let v = view.clone();
        let mut with_figure = inserts;
        with_figure.push(MenuItem::new("Figure").on_select(move |window, cx| {
            v.update(cx, |this, cx| this.stage_figure(ImageVisualKind::CircuitSchematic, window, cx));
        }));
        let mut bare = Vec::new();
        if self.active_link().is_some() {
            bare.push(item("Open Link", false, |s, w, cx| s.open_link_at_caret(w, cx)));
            bare.push(item("Copy Link Address", false, |s, w, cx| s.copy_link_address(w, cx)));
            bare.push(item("Remove Link", false, |s, w, cx| s.remove_link(w, cx)));
            bare.push(MenuItem::separator());
        }
        bare.extend([
            item("Paste", paste, |s, w, cx| s.paste_clipboard(w, cx)),
            MenuItem::separator(),
            MenuItem::submenu("Insert", with_figure),
            MenuItem::separator(),
            item("Select All", false, |s, _, cx| s.select_all_body(cx)),
        ]);
        bare
    }

    /// Cut/Copy/Paste/Select All for one text field, by kind: the title and the find query sync
    /// their document state after a menu edit, exactly as a typed Change does (set_text emits
    /// none). The replace field is read live, so it needs no sync.
    fn field_context_items(&self, kind: FieldKind, field: &Entity<TextField>, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let view = cx.entity();
        let collapsed = field.read(cx).selection().is_collapsed();
        let no_clip = cx.read_from_clipboard().and_then(|i| i.text()).is_none_or(|t| t.is_empty());
        let act = |action: fn(&mut EditorShell, FieldKind, &Entity<TextField>, &mut Window, &mut Context<EditorShell>)| {
            let v = view.clone();
            let f = field.clone();
            move |window: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| action(this, kind, &f, window, cx));
            }
        };
        vec![
            MenuItem::new("Cut").disabled(collapsed).on_select(act(Self::field_cut)),
            MenuItem::new("Copy").disabled(collapsed).on_select(act(Self::field_copy)),
            MenuItem::new("Paste").disabled(no_clip).on_select(act(Self::field_paste)),
            MenuItem::separator(),
            MenuItem::new("Select All").on_select(act(Self::field_select_all)),
        ]
    }

    /// After a menu edit to a field: title → document title + window title; find query → matches.
    fn sync_field_kind(&mut self, kind: FieldKind, field: &Entity<TextField>, window: &mut Window, cx: &mut Context<Self>) {
        match kind {
            FieldKind::Title => {
                let t = field.read(cx).text().to_string();
                window.set_window_title(if t.trim().is_empty() { "everyword" } else { &t });
                self.edit(EditGroup::Typing, cx, |d| d.title = t);
            }
            FieldKind::FindQuery => {
                self.find_query = field.read(cx).text().to_string();
                self.refresh_find();
                self.select_current_match(window, cx);
            }
            FieldKind::FindReplace => {}
        }
    }

    fn field_copy(&mut self, _kind: FieldKind, field: &Entity<TextField>, _window: &mut Window, cx: &mut Context<Self>) {
        let text = field.update(cx, |f, _| {
            let text = f.text().to_string();
            let sel = f.selection();
            let range = text.floor_char_boundary(sel.start())..text.floor_char_boundary(sel.end());
            text[range].to_string()
        });
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn field_cut(&mut self, kind: FieldKind, field: &Entity<TextField>, window: &mut Window, cx: &mut Context<Self>) {
        self.field_copy(kind, field, window, cx);
        field.update(cx, |f, cx| {
            let text = f.text().to_string();
            let sel = f.selection();
            let (s, e) = (text.floor_char_boundary(sel.start()), text.floor_char_boundary(sel.end()));
            let new: String = format!("{}{}", &text[..s], &text[e..]);
            f.set_text(&new, window, cx);
            let mut caret = f.selection();
            caret.base = s;
            caret.extent = s;
            f.set_selection(caret, window, cx);
        });
        self.sync_field_kind(kind, field, window, cx);
    }

    fn field_paste(&mut self, kind: FieldKind, field: &Entity<TextField>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(clip) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
        let clip: String = clip.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        field.update(cx, |f, cx| {
            let text = f.text().to_string();
            let sel = f.selection();
            let (s, e) = (text.floor_char_boundary(sel.start()), text.floor_char_boundary(sel.end()));
            let new = format!("{}{}{}", &text[..s], clip, &text[e..]);
            f.set_text(&new, window, cx);
            let mut caret = f.selection();
            caret.base = s + clip.len();
            caret.extent = caret.base;
            f.set_selection(caret, window, cx);
        });
        self.sync_field_kind(kind, field, window, cx);
    }

    fn field_select_all(&mut self, _kind: FieldKind, field: &Entity<TextField>, window: &mut Window, cx: &mut Context<Self>) {
        field.update(cx, |f, cx| {
            let mut sel = f.selection();
            sel.base = 0;
            sel.extent = f.text().len();
            f.set_selection(sel, window, cx);
        });
    }

    /// Undo (`undo == true`) or redo one step, restoring the selection, title and find matches.
    fn step_history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        // No field guard here: a focused text field handles its own undo before the action
        // bubbles to this shell handler, so reaching here means document undo is meant.
        let current = self.document.clone();
        let caret_now = matches!(self.edit_target, EditTarget::Body).then_some(self.sel_head);
        let restored = if undo {
            self.history.undo_with_caret(current, caret_now)
        } else {
            self.history.redo_with_caret(current, caret_now)
        };
        let Some((mut document, caret)) = restored else {
            return;
        };
        // History snapshots carry the revision of when they were recorded; a save since then
        // bumped the live copy's revision, and restoring the stale one would make every later
        // save fail the stale-copy check (the window could then never close). Keep the live
        // revision, as `restore_snapshot` does.
        document.saved_revision = self.document.saved_revision;
        self.document = document;
        // IME composition and Band editing refer to the pre-undo text/layout: both go stale
        // (a marked range in a shortened header would panic on next replace; a Band target on a
        // page that no longer exists hides typed text). Reset both; the caret snapshot restores
        // where the undone edit began.
        self.marked_range = None;
        self.edit_target = EditTarget::Body;
        if let Some(caret) = caret {
            self.sel_head = caret;
            self.sel_anchor = caret;
        }
        window.set_window_title(if self.document.title.trim().is_empty() {
            "everyword"
        } else {
            &self.document.title
        });
        self.sync_identity_fields(window, cx);
        self.clamp_selection(window, cx);
        self.refresh_find();
        self.refresh_diagnostics();
        // A restored caret names where the undone edit began; re-selecting the current find
        // match would silently move it.
        if caret.is_none() {
            self.select_current_match(window, cx);
        }
        self.caret_reveal = CaretReveal::Pending;
        self.mark_dirty(cx);
    }

    /// The single path for document mutations: applies `change`, records one undo entry (merged
    /// into the open typing/deleting run per `group`) only if the document actually changed, and
    /// schedules autosave.
    pub(crate) fn edit<R>(
        &mut self,
        group: EditGroup,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Document) -> R,
    ) -> R {
        let before = self.document.clone();
        let caret_before = matches!(self.edit_target, EditTarget::Body).then_some(self.sel_head);
        let out = change(&mut self.document);
        if self.document != before {
            self.history.record_with_caret(before, group, caret_before);
            self.refresh_find();
            self.refresh_diagnostics();
            self.mark_dirty(cx);
        }
        out
    }

    pub(crate) fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        // Crash-recovery journal: the pre-autosave edits, written atomically at most every 250 ms
        // so a crash inside the 600 ms debounce still recovers nearly everything without
        // serializing and fsyncing the whole document on every keystroke. Cleared by the next
        // good save (which also resets the cadence, so the next edit journals at once).
        let journal_due = self
            .last_journal
            .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(250));
        if journal_due
            && let Some(vault) = &self.vault
            && vault.write_journal(&self.document).is_ok()
        {
            self.last_journal = Some(now);
        }
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::Edited);
        let since = *self.dirty_since.get_or_insert(now);
        // Debounce 600ms from the last edit, but flush at least every 3s of continuous typing.
        let wait = (since + Duration::from_secs(3)).saturating_duration_since(now)
            .min(Duration::from_millis(600));
        let timer = cx.background_executor().timer(wait);
        // Replacing the autosave slot drops any pending retry task; clear its flag with it,
        // or a later failure would see a stuck `true` and never schedule a retry again.
        self.save_retry_pending = false;
        self.autosave = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let Ok(Some((revision, snapshot, vault))) = this.update(cx, |this, cx| {
                let SaveState::Dirty { revision } = this.save_state else { return None };
                this.save_state = SaveState::Saving { revision };
                cx.notify();
                Some((revision, this.document.clone(), this.vault.clone()))
            }) else { return };
            let prepared = cx.background_spawn(async move {
                let vault = vault.ok_or_else(|| "Local vault unavailable".to_string())?;
                let mut snapshot = snapshot;
                let pending = vault.prepare_document(&mut snapshot).map_err(|e| e.to_string())?;
                Ok::<_, String>((pending, snapshot.saved_revision))
            }).await;
            let _ = this.update(cx, |this, cx| {
                if this.save_state == (SaveState::Saving { revision }) {
                    let result = prepared.and_then(|(p, rev)| {
                        p.commit().map(|_| rev).map_err(|e| e.to_string())
                    });
                    let failed = result.is_err();
                    this.save_state = transition_save_state(this.save_state.clone(), match result {
                        Ok(rev) => {
                            this.document.saved_revision = rev;
                            if let Some(vault) = &this.vault {
                                let id = this.document.id.clone();
                                let _ = vault.save_history(&id, &this.history);
                                let _ = vault.clear_journal(&id);
                            }
                            this.dirty_since = None;
                            this.last_journal = None;
                            this.save_retry_pending = false;
                            this.confirm_saved(cx);
                            SaveEvent::FlushSucceeded { flushed_revision: revision }
                        }
                        Err(reason) => SaveEvent::FlushFailed { reason },
                    });
                    if failed {
                        this.schedule_save_retry(cx);
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Retries a failed save after a pause (a transient full disk / locked file recovers on its
    /// own), bounded to 30s from when the document first went dirty so a permanently broken
    /// vault does not retry forever.
    fn schedule_save_retry(&mut self, cx: &mut Context<Self>) {
        if self.save_retry_pending || self.vault.is_none() {
            return;
        }
        let deadline = self.dirty_since.map(|since| since + Duration::from_secs(30));
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return;
        }
        self.dirty_since.get_or_insert_with(Instant::now);
        self.save_retry_pending = true;
        let timer = cx.background_executor().timer(Duration::from_secs(2));
        self.autosave = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.save_retry_pending = false;
                if matches!(this.save_state, SaveState::Failed { .. } | SaveState::Dirty { .. }) {
                    this.flush_save(cx);
                }
            });
        }));
    }

    pub(crate) fn save_style_set_to_vault(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            self.note("Local vault unavailable", cx);
            cx.notify();
            return;
        };
        let base_slug = self
            .document
            .styles
            .name
            .to_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        if base_slug.trim_matches('-').is_empty() {
            self.note("Give the style set a name with at least one letter or digit", cx);
            cx.notify();
            return;
        }
        // Distinct names can slugify alike ("Föö!" / "F--"): never silently overwrite a different
        // set saved under this slug — pick the next free suffix instead.
        let mut slug = base_slug.clone();
        let mut suffix = 2u32;
        while let Ok(existing) = vault.load_style_set(&slug) {
            if existing.name == self.document.styles.name {
                break;
            }
            slug = format!("{base_slug}-{suffix}");
            suffix += 1;
        }
        match vault.save_style_set(&slug, &self.document.styles) {
            Ok(_) => {
                self.saved_style_sets = vault.list_style_sets().unwrap_or_default();
                self.note(format!("Saved style set '{slug}'"), cx);
            }
            Err(err) => {
                self.note(format!("Vault error: {err}"), cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn load_style_set_from_vault(
        &mut self,
        slug: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = &self.vault else {
            return;
        };
        match vault.load_style_set(slug) {
            Ok(set) => {
                self.edit(EditGroup::Discrete, cx, |d| d.apply_style_set(set));
                self.sync_inspector_widgets(window, cx);
                self.note(format!("Applied vault set '{slug}'"), cx);
            }
            Err(e) => self.note(format!("Could not load '{slug}': {e}"), cx),
        }
        cx.notify();
    }

    pub(crate) fn load_template(
        &mut self,
        template: TemplateKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(EditGroup::Discrete, cx, |d| {
            let mut replacement = Document::from_template(template);
            // A template replaces the content, not the document's identity: its id, vault
            // revision (the stale-copy save check compares it), and browser metadata stay.
            replacement.id.clone_from(&d.id);
            replacement.saved_revision = d.saved_revision;
            replacement.tags.clone_from(&d.tags);
            replacement.folder.clone_from(&d.folder);
            *d = replacement;
        });
        window.set_window_title(&self.document.title);
        self.sync_identity_fields(window, cx);
        self.set_caret(DocPos::default(), window, cx);
        self.note(format!("Loaded {} template", template.label()), cx);
        window.focus(&self.doc_focus, cx);
    }

    fn flush_save(&mut self, cx: &mut Context<Self>) {
        // A mashed Ctrl/Cmd+S on an unchanged document is a no-op, not ten whole-document
        // serializations and fsyncs. The autosave path still commits every edit.
        if matches!(self.save_state, SaveState::Saved { .. }) {
            return;
        }
        self.autosave = None;
        self.save_retry_pending = false;
        let rev = match self.save_state {
            SaveState::Saved { revision }
            | SaveState::Dirty { revision }
            | SaveState::Saving { revision }
            | SaveState::Failed { revision, .. } => revision,
        };
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::FlushStarted);
        let outcome = match &self.vault {
            Some(vault) => {
                // Cloned vault handle so the document can be borrowed mutably for the revision bump.
                let vault = vault.clone();
                vault
                    .save_document(&mut self.document)
                    .map(|_| ())
                    .map_err(|err| err.to_string())
            }
            None => Err("Local vault unavailable".to_owned()),
        };
        let failed = outcome.is_err();
        self.save_state = match outcome {
            Ok(()) => {
                if let Some(vault) = &self.vault {
                    let _ = vault.save_history(&self.document.id, &self.history);
                    let _ = vault.clear_journal(&self.document.id);
                }
                self.dirty_since = None;
                self.last_journal = None;
                self.save_retry_pending = false;
                self.confirm_saved(cx);
                transition_save_state(
                    self.save_state.clone(),
                    SaveEvent::FlushSucceeded {
                        flushed_revision: rev,
                    },
                )
            }
            Err(err) => transition_save_state(
                self.save_state.clone(),
                SaveEvent::FlushFailed {
                    reason: err,
                },
            ),
        };
        if failed {
            self.dirty_since.get_or_insert_with(Instant::now);
            self.schedule_save_retry(cx);
        }
        cx.notify();
    }

    /// The save dot's mint pulse, after every save. A landed save also changes what the
    /// vault listings show (title, words, modified time), so the cache refreshes next render.
    fn confirm_saved(&mut self, _cx: &App) {
        self.saves = self.saves.wrapping_add(1);
        self.mark_vault_cache_dirty();
    }

    fn mark_vault_cache_dirty(&self) {
        if let Ok(mut cache) = self.vault_cache.try_borrow_mut() {
            cache.dirty = true;
        }
    }

    /// The vault listings for the Document panel, refreshed from disk only when dirty.
    fn vault_cache(&self) -> std::cell::RefMut<'_, VaultCache> {
        let mut cache = self.vault_cache.borrow_mut();
        if cache.dirty {
            cache.dirty = false;
            match &self.vault {
                Some(vault) => {
                    cache.documents = vault.list_documents().unwrap_or_default();
                    cache.snapshots = vault.list_snapshot_headers(&self.document.id).unwrap_or_default();
                }
                None => {
                    cache.documents.clear();
                    cache.snapshots.clear();
                }
            }
        }
        cache
    }

    fn can_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The web has no vault by design and closes freely. But a vault that exists and
        // failed to open means this session's edits were never saved anywhere: warn once
        // (export first), then allow the close the user was promised they could retry.
        if self.vault.is_none() {
            if self.vault_failed_open
                && !matches!(self.save_state, SaveState::Saved { .. })
                && !self.close_warned_without_vault
            {
                self.close_warned_without_vault = true;
                menus::show_error(
                    "Nothing has been saved",
                    "The local vault could not be opened, so this document's edits exist only in this window. \
                     Use File → Export Document to keep a copy, then close again.".to_string(),
                    window,
                    cx,
                );
                return false;
            }
            return true;
        }
        if !matches!(self.save_state, SaveState::Saved { .. }) {
            self.flush_save(cx);
        }
        if let SaveState::Failed { reason, .. } = &self.save_state {
            menus::show_error("Couldn’t save before closing", format!("{reason}. Use File → Export Document to save a copy."), window, cx);
            return false;
        }
        true
    }

    fn save_status_meta(&self, cx: &App) -> (u32, &'static str) {
        match self.save_state {
            SaveState::Saved { .. } => (palette(cx).mint, "Saved"),
            SaveState::Dirty { .. } | SaveState::Saving { .. } => (palette(cx).amber, "Saving"),
            SaveState::Failed { .. } => (palette(cx).coral, "Save failed"),
        }
    }
}

impl EntityInputHandler for EditorShell {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.active_unit_text();
        let range = utf16_range_to_utf8(&text, range_utf16);
        *adjusted_range = Some(utf8_range_to_utf16(&text, range.clone()));
        text.get(range).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.active_unit_text();
        if matches!(self.edit_target, EditTarget::Band { .. }) {
            let u16_off = utf8_offset_to_utf16(&text, self.band_caret);
            return Some(UTF16Selection {
                range: u16_off..u16_off,
                reversed: false,
            });
        }
        let (start, end) = self.ordered_selection();
        let range = if start.block_idx == end.block_idx && start.cell_idx == end.cell_idx {
            start.offset..end.offset
        } else {
            self.sel_head.offset..self.sel_head.offset
        };
        Some(UTF16Selection {
            range: utf8_range_to_utf16(&text, range),
            reversed: self.sel_head < self.sel_anchor,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let text = self.active_unit_text();
        self.marked_range
            .clone()
            .map(|r| utf8_range_to_utf16(&text, r))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace_active_text(range_utf16, new_text, cx);
        self.marked_range = None;
        match self.edit_target {
            EditTarget::Band { .. } => self.band_caret = inserted.end,
            EditTarget::Body => {
                let caret = DocPos { offset: inserted.end, ..self.sel_head };
                // Keep the pending typing format while typing continues at this caret.
                let typing_fmt = self.pending_format.clone();
                self.set_caret(caret, window, cx);
                self.pending_format = typing_fmt;
            }
        }
        self.caret_reveal = CaretReveal::Pending;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace_active_text(range_utf16, new_text, cx);
        self.marked_range = (!new_text.is_empty()).then_some(inserted.clone());
        let sel = new_selected_range_utf16
            .map(|u| utf16_range_to_utf8(new_text, u))
            .unwrap_or(new_text.len()..new_text.len());
        match self.edit_target {
            EditTarget::Band { .. } => self.band_caret = inserted.start + sel.end,
            EditTarget::Body => {
                self.sel_anchor = DocPos { offset: inserted.start + sel.start, ..self.sel_head };
                self.sel_head = DocPos { offset: inserted.start + sel.end, ..self.sel_head };
            }
        }
        self.caret_reveal = CaretReveal::Pending;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let EditTarget::Band { page_idx, slot } = self.edit_target {
            let text = self.band_text(slot).to_string();
            let range = utf16_range_to_utf8(&text, range_utf16);
            return self.band_caret_bounds(page_idx, slot, range.start, window);
        }
        let text = self.active_unit_text();
        let range = utf16_range_to_utf8(&text, range_utf16);
        Some(self.doc_layout.caret_bounds(DocPos::cell(
            self.sel_head.block_idx,
            self.sel_head.cell_idx,
            range.start,
        )))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if let EditTarget::Band { page_idx, slot } = self.edit_target
            && self.doc_layout.band_slot_for_point(point) == Some((page_idx, slot))
        {
            let text = self.band_text(slot).to_string();
            let offset = self.band_offset_for_point(page_idx, slot, point, window);
            return Some(utf8_offset_to_utf16(&text, offset));
        }
        let pos = self.doc_layout.pos_for_point(point);
        let text = self.document.blocks.get(pos.block_idx)?.cell_text(pos.cell_idx);
        Some(utf8_offset_to_utf16(&text, pos.offset))
    }
}

/// The inspector's body, a view of its own so its contents are only rebuilt when the editor changes.
struct InspectorContent {
    owner: parallax::gpui::WeakEntity<EditorShell>,
    scroll: ScrollHandle,
}

impl Render for InspectorContent {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        let mode = owner.read(cx).inspector.view();
        ScrollView::new("inspector-scroll")
            .size_full()
            .track_scroll(&self.scroll)
            .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
            .accessibility_label("Inspector")
            .child(div().p(px(Grid::INSPECTOR_PAD)).child(inspector::render_inspector(mode, owner)))
            .into_any_element()
    }
}

/// What the bar shows; the bar is a cached view that only re-renders when this changes.
#[derive(Clone, PartialEq)]
struct BarState {
    /// Wide enough for the bar's labels (`@container (max-width: 1120px)` hides them).
    labels: bool,
    /// Phone width: the insert cluster, undo/redo and export live in one overflow dropdown.
    overflow: bool,
    /// The title field's selection is collapsed (its context menu's Cut/Copy enable from this,
    /// so selecting title text re-renders the cached bar).
    title_collapsed: bool,
    /// The clipboard holds no text (Paste enablement for the title's menu).
    clipboard_empty: bool,
    navigator_open: bool,
    inspector: Option<InspectorMode>,
    staging_open: bool,
    can_undo: bool,
    can_redo: bool,
    status: (u32, &'static str),
    /// Restarts the save dot's ring when it changes.
    saves: u32,
    /// `.doc-title`'s `field-sizing: content`: the title's own width, within its limits.
    title_w: f32,
}

struct Bar {
    owner: Entity<EditorShell>,
    state: BarState,
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner.update(cx, |shell, cx| shell.render_bar(&self.state, window, cx))
    }
}

/// An insert button in the bar's middle: id, label, accessible name, icon and what it inserts.
type Insert = (&'static str, &'static str, &'static str, IconGlyph, fn(&mut EditorShell, &mut Window, &mut Context<EditorShell>));

/// `.bar-mid`: the bar's insert buttons, in order. The figure sheet's button sits after Table.
const INSERTS: [Insert; 9] = [
    ("bar-text", "Text", "Insert paragraph", IconGlyph::Text, |s, w, cx| {
        s.insert_block_here("body", BlockKind::paragraph(""), 0, w, cx)
    }),
    ("bar-table", "Table", "Insert table", IconGlyph::Table, |s, w, cx| s.insert_table(w, cx)),
    ("bar-code", "Code", "Insert code block", IconGlyph::Code, |s, w, cx| s.insert_code_block(w, cx)),
    ("bar-callout", "Callout", "Insert callout", IconGlyph::Callout, |s, w, cx| s.insert_callout(w, cx)),
    ("bar-rule", "Rule", "Insert rule", IconGlyph::Rule, |s, w, cx| s.insert_divider(w, cx)),
    ("bar-checklist", "Checklist", "Insert checklist", IconGlyph::Checklist, |s, w, cx| s.insert_checklist(w, cx)),
    ("bar-math", "Math", "Insert equation", IconGlyph::Math, |s, w, cx| s.insert_math(w, cx)),
    ("bar-break", "Break", "Insert page break", IconGlyph::PageBreak, |s, w, cx| s.insert_page_break(w, cx)),
    ("bar-toc", "Contents", "Insert table of contents", IconGlyph::Toc, |s, w, cx| s.insert_toc(w, cx)),
];

/// An export menu row: its label and what it exports.
type ExportRow = (&'static str, fn() -> menus::Export);

/// The export menu's rows.
const EXPORTS: [ExportRow; 6] = [
    ("Document…", || menus::Export::Document),
    ("Plain text…", || menus::Export::Rendered(ExportFormat::PlainText)),
    ("Markdown…", || menus::Export::Rendered(ExportFormat::Markdown)),
    ("HTML…", || menus::Export::Rendered(ExportFormat::Html)),
    ("PDF…", || menus::Export::Binary(menus::BinaryExport::Pdf)),
    ("Word (DOCX)…", || menus::Export::Binary(menus::BinaryExport::Docx)),
];

/// The selection bar's buttons: the format each toggles, its glyph and how the glyph is drawn.
pub(crate) const SELBAR: [(FormatFlag, &str, &str); 4] = [
    (FormatFlag::Bold, "B", "Bold"),
    (FormatFlag::Italic, "I", "Italic"),
    (FormatFlag::Underline, "U", "Underline"),
    (FormatFlag::Strikethrough, "S", "Strikethrough"),
];
/// The format rows shared by the canvas and selection-bar context menus: each toggle shows its
/// state as a check, and acts on the selection (or the caret's next typing) like the buttons do.
pub(crate) fn format_context_items(view: &Entity<EditorShell>, format: &TextFormat) -> Vec<MenuItem> {
    let flags: [(FormatFlag, &str); 5] = [
        (FormatFlag::Bold, "Bold"),
        (FormatFlag::Italic, "Italic"),
        (FormatFlag::Underline, "Underline"),
        (FormatFlag::Strikethrough, "Strikethrough"),
        (FormatFlag::InlineCode, "Inline Code"),
    ];
    let mut items: Vec<MenuItem> = flags
        .into_iter()
        .map(|(flag, label)| {
            let v = view.clone();
            MenuItem::checkbox(label, format.has(flag)).on_select(move |window, cx| {
                v.update(cx, |this, cx| this.toggle_format_on_active(flag, window, cx));
            })
        })
        .collect();
    let v = view.clone();
    items.push(MenuItem::new("Clear Formatting").on_select(move |window, cx| {
        v.update(cx, |this, cx| this.clear_character_overrides(window, cx));
    }));
    items
}

/// A text format's glyph (B, I, U, S) set in the look it gives, for the selection bar's buttons and the
/// inspector's format toggles. Either changes a selection's text, or a bare caret's next typing.
pub(crate) fn format_glyph(cx: &App, flag: FormatFlag, glyph_text: &'static str, serif: SharedString) -> parallax::gpui::Div {
    div()
        .font_family(serif)
        .font_weight(GpuiFontWeight::MEDIUM)
        .text_color(palette(cx).ink_h())
        .map(|d| match flag {
            FormatFlag::Bold => d.font_weight(GpuiFontWeight::BOLD),
            FormatFlag::Italic => d.italic(),
            FormatFlag::Underline => d.underline(),
            _ => d.line_through(),
        })
        .child(glyph_text)
}

/// `.selbar`: six buttons two pixels apart inside a unit of glass (sized at render from the
/// touch scale — see `selbar_at`).
/// How far the selection bar keeps from the stage's sides (`clamp(110, x, w - 110)`).
const SELBAR_EDGE: f32 = 110.;

impl EditorShell {
    fn render_bar(&self, state: &BarState, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let labels = state.labels;
        let overflow = state.overflow;
        let (status_hex, status_label) = state.status;
        let view = cx.entity();
        let close: Activate = Rc::new(move |window, cx| {
            view.update(cx, |this, cx| {
                if this.can_close(window, cx) {
                    window.remove_window();
                }
            });
        });
        let close_for_ctx = close.clone();
        let (dots_hot, on_dots_hover) = ui::hovered(&"traffic-dots".into(), window, cx);
        // No container gap: each dot's hit box is exactly the design pitch (dot + 2u), so the
        // three boxes tile back-to-back. A gap on top of enlarged targets pushed the visible
        // circles far apart (32px centres for 12px dots).
        let dots = div()
            .id("traffic-dots")
            .on_hover(on_dots_hover)
            .flex()
            .items_center()
            .pl(px(Grid::U * 2.))
            .pr(px(Grid::U * 2.5))
            .child(traffic_dot("tl-close", palette(cx).coral, "Close window", dots_hot, window, cx, close))
            .child(traffic_dot(
                "tl-minimize",
                palette(cx).amber,
                "Minimize window",
                dots_hot,
                window,
                cx,
                Rc::new(|w: &mut Window, _: &mut App| w.minimize_window()),
            ))
            .child(traffic_dot(
                "tl-zoom",
                palette(cx).mint,
                "Zoom window",
                dots_hot,
                window,
                cx,
                Rc::new(|w: &mut Window, _: &mut App| w.zoom_window()),
            ));

        // `.save`: the status dot (mint once saved, pulsing on each save) and its word.
        let save = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(Grid::U * 1.5))
            .text_size(px(Grid::TEXT_SMALL))
            .text_color(palette(cx).ink2_h())
            .child(
                // `.save i { transition: background-color var(--t-open) }`, and `pulse0`/`pulse1`: a mint
                // box-shadow that spreads to two units and fades. The ring takes a new id per save, which
                // restarts it as the design's alternating class does; the dot keeps its own, so its colour fades.
                div()
                    .id("save-dot")
                    .relative()
                    .flex_none()
                    .size(px(Grid::U * 1.5))
                    .rounded_full()
                    .bg(rgb(status_hex))
                    .when(state.saves > 0, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("save-ring-{}", state.saves)))
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .shadow(vec![save_ring(motion::PULSE_SPREAD, Hsla::transparent_black())])
                                .transition(Props::SHADOW, timing(PULSE_MS, motion::EASE_OUT))
                                .starting_style(|s| s.shadow(vec![save_ring(0., rgb(palette(cx).mint).into())])),
                        )
                    })
                    .transition(Props::COLORS, timing(motion::OPEN_MS, motion::EASE)),
            )
            .child(status_label);
        let drag_area = |id: &'static str| {
            div()
                .id(id)
                .flex_1()
                .min_w(px(Grid::U))
                .h_full()
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _| {
                    if event.click_count >= 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                })
        };
        let close_item = {
            let c = close_for_ctx;
            MenuItem::new("Close Window").on_select(move |w, cx| c(w, cx))
        };
        let dots = ui::ctx_menu(
            "traffic-context",
            "Window",
            dots,
            vec![
                close_item,
                MenuItem::new("Minimize").on_select(|w, _| w.minimize_window()),
                MenuItem::new("Zoom").on_select(|w, _| w.zoom_window()),
            ],
        );
        let left = div()
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(Grid::U))
            .child(dots)
            .child(
                Btn::new("bar-navigator", Kind::Ghost)
                    .bar()
                    .icon(IconGlyph::Sidebar)
                    .title("Pages and outline")
                    .on(state.navigator_open)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.navigator = this.navigator.toggled();
                        cx.notify();
                    })),
            )
            .child(
                div().flex_shrink_1().min_w(px(Grid::U * 10.)).w(px(state.title_w)).child(ui::ctx_menu(
                    "title-context",
                    "Document title",
                    self.title_field.clone(),
                    self.field_context_items(FieldKind::Title, &self.title_field, cx),
                )),
            )
            .when(labels, |d| d.child(save))
            .child(drag_area("bar-drag-start"));

        let insert = |(id, label, title, icon, run): Insert, cx: &mut Context<Self>| {
            Btn::new(id, Kind::Ghost)
                .bar()
                .icon(icon)
                .title(title)
                .when(labels, |b| b.label(label))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| run(this, window, cx)))
        };
        let anchors = self.anchors.clone();
        let figure = div()
            .relative()
            .child(
                Btn::new("bar-figure", Kind::Ghost)
                    .bar()
                    .icon(IconGlyph::Figure)
                    .title("Stage a figure")
                    .when(labels, |b| b.label("Figure"))
                    .on(state.staging_open)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        // Idempotent: a burst of clicks keeps one sheet open on the same figure.
                        if !matches!(this.image_staging, ImageStagingState::Staging { .. }) {
                            this.stage_figure(ImageVisualKind::CircuitSchematic, window, cx);
                        }
                    })),
            )
            .child(canvas(move |b, _, _| anchors.figure_button.set(b), |_, _, _, _| {}).absolute().inset_0());
        let [text, table, rest @ ..] = INSERTS;
        // The insert cluster slides in afresh when the layout mode crosses (labels
        // appear/disappear) instead of teleporting between shapes. A slide-in replay keyed by
        // mode, not a Presence swap: panes in flow would sprawl the bar's flex row.
        let mid: AnyElement = if overflow {
            div().flex_none().into_any_element()
        } else {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .child(insert(text, cx))
                .child(insert(table, cx))
                .child(figure)
                .children(rest.into_iter().map(|i| insert(i, cx)))
                .animate(SharedString::from(format!("bar-mid-{labels}")))
                .add_effects(motion::overlap_in())
                .into_any_element()
        };

        let view = cx.entity();
        let export = DropdownMenu::new("bar-export")
            .anchor(parallax::gpui::Anchor::TopRight)
            .trigger(Btn::new("bar-export-button", Kind::Ghost).bar().icon(IconGlyph::Export).title("Export").into_button())
            .accessibility_label("Export")
            .items(EXPORTS.map(|(label, export)| {
                let view = view.clone();
                MenuItem::new(label).on_select(move |window, cx| {
                    view.update(cx, |this, cx| this.export(export(), window, cx));
                })
            }));
        // Compact bar: everything that does not fit, behind one ellipsis. The same actions, by
        // the same data tables (`INSERTS`, `EXPORTS`), read as menu rows instead of buttons.
        let overflow_menu = {
            let mut items: Vec<MenuItem> = Vec::new();
            for (_, _, title, _, run) in INSERTS {
                let v = view.clone();
                items.push(MenuItem::new(title).on_select(move |window, cx| {
                    v.update(cx, |this, cx| run(this, window, cx));
                }));
            }
            let v = view.clone();
            items.push(MenuItem::new("Stage a figure").on_select(move |window, cx| {
                v.update(cx, |this, cx| {
                    if !matches!(this.image_staging, ImageStagingState::Staging { .. }) {
                        this.stage_figure(ImageVisualKind::CircuitSchematic, window, cx);
                    }
                });
            }));
            let v = view.clone();
            items.push(MenuItem::new("Undo").on_select(move |window, cx| {
                v.update(cx, |this, cx| this.step_history(true, window, cx));
            }));
            let v = view.clone();
            items.push(MenuItem::new("Redo").on_select(move |window, cx| {
                v.update(cx, |this, cx| this.step_history(false, window, cx));
            }));
            for (label, export) in EXPORTS {
                let v = view.clone();
                items.push(MenuItem::new(format!("Export: {label}")).on_select(move |window, cx| {
                    v.update(cx, |this, cx| this.export(export(), window, cx));
                }));
            }
            DropdownMenu::new("bar-overflow")
                .anchor(parallax::gpui::Anchor::TopRight)
                .trigger(
                    Btn::new("bar-overflow-button", Kind::Ghost)
                        .bar()
                        .icon(IconGlyph::More)
                        .title("More actions")
                        .into_button(),
                )
                .accessibility_label("More actions")
                .items(items)
        };
        let (v_mode, v_close) = (view.clone(), view.clone());
        let modes = Seg::new(
            "bar-inspector",
            "Inspector",
            InspectorMode::ALL.map(|(_, label, icon)| (label, Some(icon))),
            state.inspector.and_then(|m| InspectorMode::ALL.iter().position(|(mode, _, _)| *mode == m)),
        )
        .bar()
        .hide_text(!labels)
        .on_change(move |ix, _, cx| {
            v_mode.update(cx, |this, cx| {
                if let Some(&(mode, _, _)) = InspectorMode::ALL.get(ix) {
                    this.inspector = this.inspector.chose(mode);
                    cx.notify();
                }
            });
        })
        .on_deselect(move |_, cx| {
            v_close.update(cx, |this, cx| {
                this.inspector = this.inspector.toggled();
                cx.notify();
            });
        })
        .build(false);
        // Undo/redo/export and the overflow menu slide in afresh at the Compact crossing,
        // mirroring the insert cluster on the other side of the bar.
        let right_actions: AnyElement = if overflow {
            div()
                .flex()
                .child(overflow_menu)
                .animate(SharedString::from("bar-right-overflow"))
                .add_effects(motion::overlap_in())
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(Grid::U))
                .child(
                    Btn::new("bar-undo", Kind::Ghost)
                        .bar()
                        .icon(IconGlyph::Undo)
                        .title("Undo")
                        .disabled(!state.can_undo)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.step_history(true, window, cx))),
                )
                .child(
                    Btn::new("bar-redo", Kind::Ghost)
                        .bar()
                        .icon(IconGlyph::Redo)
                        .title("Redo")
                        .disabled(!state.can_redo)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.step_history(false, window, cx))),
                )
                .child(export)
                .animate(SharedString::from("bar-right-full"))
                .add_effects(motion::overlap_in())
                .into_any_element()
        };
        let right = div()
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(Grid::U))
            .child(drag_area("bar-drag-end"))
            .child(right_actions)
            .child(div().ml(px(Grid::U)).child(modes));

        // Hairlines flank the insert cluster so the bar reads as three groups (document, insert,
        // window/inspector) instead of one run of buttons. No cluster, no hairlines.
        let divider = || div().flex_none().w(px(1.)).h(px(16.)).bg(palette(cx).veil(Veil::THUMB));
        let (divider_a, divider_b) = (divider(), divider());
        // Chrome over the desk takes the pointer (the canvas under it never shows its I-beam or takes a
        // click here); the wheel still scrolls the canvas that runs under the bar.
        glass(div(), cx, palette(cx).chrome_glass, GlassEdge::Bottom)
            .block_mouse_except_scroll()
            .size_full()
            .px(px(Grid::BAR_PAD))
            .flex()
            .items_center()
            .gap(px(Grid::U * 3.))
            .child(left)
            .when(!overflow, |d| d.child(divider_a))
            .child(mid)
            .when(!overflow, |d| d.child(divider_b))
            .child(right)
            .into_any_element()
    }

    /// `Navigator`: page thumbnails or the outline, on docked glass at the left.
    fn render_navigator(&self, tab: NavTab, current_page: usize, nav_w: f32, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let v_tab = view.clone();
        let tabs = Seg::new(
            "navigator-tabs",
            "Navigator",
            NavTab::ALL.map(|(_, label)| (label, None)),
            NavTab::ALL.iter().position(|(t, _)| *t == tab),
        )
        .on_change(move |ix, _, cx| {
            v_tab.update(cx, |this, cx| {
                if let Some(&(tab, _)) = NavTab::ALL.get(ix) {
                    this.navigator = Dock::Open(tab);
                    cx.notify();
                }
            });
        })
        .build(true);
        let layout = self.doc_layout.clone();
        let outline_styles = self.document.styles.clone();
        let outline: Vec<(usize, String, StyleId, inspector::OutlineLevel)> = self
            .document
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                matches!(b.kind, BlockKind::Paragraph { .. })
                    && (b.style.as_str() == "title" || outline_styles.outline_level_of(&b.style).is_some())
            })
            .map(|(ix, b)| {
                let level = if b.style.as_str() == "title"
                    || outline_styles.outline_level_of(&b.style) == Some(1)
                {
                    inspector::OutlineLevel::Top
                } else {
                    inspector::OutlineLevel::Nested
                };
                (ix, b.plain_text(), b.style.clone(), level)
            })
            .collect();
        let caret_block = self.sel_head.block_idx;
        let body = ui::swap("navigator-swap", format!("nav-{tab:?}"), move |window, cx| {
            let view = view.clone();
            let rows: Vec<AnyElement> = match tab {
                NavTab::Pages => (0..layout.page_count())
                    .map(|page| page_thumb(page, page == current_page, nav_w, layout.clone(), view.clone(), window, cx))
                    .collect(),
                NavTab::Outline => outline
                    .iter()
                    .enumerate()
                    .map(|(i, entry)| outline_row(i, entry, entry.0 == caret_block, view.clone(), window, cx))
                    .collect(),
            };
            div().flex().flex_col().gap(px(Grid::U)).children(rows).into_any_element()
        });
        glass(div(), cx, palette(cx).chrome_glass, GlassEdge::Right)
            .occlude()
            .id("navigator")
            .aria_label("Navigator")
            .w(px(nav_w))
            .h_full()
            .flex()
            .flex_col()
            .child(div().flex_none().p(px(Grid::INSPECTOR_PAD)).pb(px(Grid::U)).child(tabs))
            .child(
                ScrollView::new("navigator-scroll")
                    .flex_1()
                    .min_h_0()
                    .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
                    .accessibility_label("Pages and outline")
                    .child(div().px(px(Grid::INSPECTOR_PAD)).pt(px(Grid::U)).pb(px(Grid::INSPECTOR_PAD)).child(body)),
            )
            .into_any_element()
    }

    /// Scrolls the canvas so `page` sits under the bar.
    fn reveal_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(sheet) = self.doc_layout.pages.get(page).map(|p| p.sheet_bounds) else {
            return;
        };
        let target = self.anchors.stage.get().top() + px(Grid::CANVAS_TOP_PAD);
        let offset = self.canvas_scroll.offset();
        self.canvas_scroll.set_offset(point(offset.x, (offset.y - (sheet.top() - target)).min(px(0.))));
        cx.notify();
    }

    /// The page under the reading line, a third of the way down the stage.
    fn current_page(&self) -> usize {
        let stage = self.anchors.stage.get();
        let line = stage.top() + stage.size.height / 3.;
        let pages = &self.doc_layout.pages;
        pages
            .iter()
            .position(|p| p.sheet_bounds.bottom() + px(Grid::PAGE_GAP) > line)
            .unwrap_or(pages.len().saturating_sub(1))
    }
}

/// A navigator page thumbnail: the page's shape in miniature (its rows as rules of ink, its figures
/// and tables as wells), ringed in violet when it is the page being read.
fn page_thumb(
    page: usize,
    on: bool,
    nav_w: f32,
    layout: Rc<DocumentLayout>,
    view: Entity<EditorShell>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(sheet) = layout.pages.get(page).map(|p| p.sheet_bounds) else {
        return div().into_any_element();
    };
    let v_ctx = view.clone();
    let thumb_w = (nav_w - Grid::NAV_THUMB_INSET * 2.).max(Grid::U * 10.);
    let k = thumb_w / sheet.size.width.as_f32().max(1.);
    let thumb_h = sheet.size.height.as_f32() * k;
    let ring = 2. + 1.5;
    let id = SharedString::from(format!("nav-page-{page}"));
    let (over, on_hover) = ui::hovered(&id, window, cx);
    let paper = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let map = |r: Bounds<Pixels>| {
                Bounds::new(
                    point(b.left() + (r.left() - sheet.left()) * k, b.top() + (r.top() - sheet.top()) * k),
                    size(r.size.width * k, r.size.height * k),
                )
            };
            window.paint_quad(parallax::gpui::fill(b, rgb(ChromeColors::PAPER)));
            for deco in layout.decorations.iter().filter(|d| sheet.contains(&d.bounds.origin)) {
                if let Some(hex) = deco.background_rgb {
                    window.paint_quad(parallax::gpui::fill(map(deco.bounds), rgb(hex)));
                }
            }
            for row in layout.rows.iter().filter(|r| r.page_idx == page) {
                let (rect, hex) = match &row.kind {
                    VisualRowKind::Text { text_origin, shaped, .. } => (
                        Bounds::new(*text_origin + point(px(0.), row.line_height * 0.3), size(shaped.width, row.line_height * 0.4)),
                        ChromeColors::GHOST,
                    ),
                    VisualRowKind::Image { image_bounds, .. } => (*image_bounds, ChromeColors::PAPER_WELL),
                    VisualRowKind::TableRow { .. } | VisualRowKind::Divider { .. } => (row.row_bounds, ChromeColors::PAPER_RULE),
                };
                window.paint_quad(parallax::gpui::fill(map(rect), rgb(hex)));
            }
        },
    )
    .size_full();
    let button = div()
        .id(id.clone())
        .role(parallax::gpui::Role::Button)
        .aria_label(SharedString::from(format!("Page {}", page + 1)))
        .aria_selected(on)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(Grid::U))
        .pt(px(Grid::U * 2.))
        .pb(px(Grid::U))
        .rounded(px(Grid::CONTROL_RADIUS))
        .cursor_pointer()
        .text_size(px(Grid::TEXT_SMALL))
        .text_color(rgb(if on || over { palette(cx).ink } else { palette(cx).ink2 }))
        .on_hover(on_hover)
        .on_click(move |_, _, cx| view.update(cx, |this, cx| this.reveal_page(page, cx)))
        .child(
            div()
                .relative()
                .w(px(thumb_w))
                .h(px(thumb_h))
                .rounded(px(1.))
                .child(paper)
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-ring))
                            .left(px(-ring))
                            .w(px(thumb_w + ring * 2.))
                            .h(px(thumb_h + ring * 2.))
                            .rounded(px(1. + ring))
                            .border(px(1.5))
                            .border_color(palette(cx).violet_h()),
                    )
                }),
        )
        .child((page + 1).to_string())
        .transition(Props::COLORS, motion::hover());
    let thumb = pressable(id.clone(), false, button, |d| d, window, cx)
        .animate(SharedString::from(format!("nav-page-in-{page}")))
        .add_effects(row_in(page));
    ui::ctx_menu(
        SharedString::from(format!("nav-page-ctx-{page}")),
        "Page",
        thumb,
        vec![MenuItem::new(format!("Go to Page {}", page + 1)).on_select(move |_, cx| {
            v_ctx.update(cx, |this, cx| this.reveal_page(page, cx));
        })],
    )
    .into_any_element()
}

/// An outline row: headings in ink, questions and second-level headings indented.
fn outline_row(
    index: usize,
    (block, text, style, level): &(usize, String, StyleId, inspector::OutlineLevel),
    on: bool,
    view: Entity<EditorShell>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (block, text) = (*block, text.clone());
    let id = SharedString::from(format!("nav-outline-{block}"));
    let (over, on_hover) = ui::hovered(&id, window, cx);
    let _ = style;
    let (strong, indented) = (*level == inspector::OutlineLevel::Top, *level == inspector::OutlineLevel::Nested);
    let (v_ctx, heading_text) = (view.clone(), text.clone());
    let row = div()
        .id(id)
        .role(parallax::gpui::Role::Button)
        .aria_label(SharedString::from(text.clone()))
        .aria_selected(on)
        .flex_none()
        .h(px(Grid::CONTROL_H))
        .flex()
        .items_center()
        .px(px(Grid::U * 2.))
        .when(indented, |d| d.pl(px(Grid::U * 5.)))
        .rounded(px(Grid::CONTROL_RADIUS))
        .cursor_pointer()
        .text_color(rgb(if strong || on || over { palette(cx).ink } else { palette(cx).ink2 }))
        .bg(match (on, over) {
            (true, _) => palette(cx).veil(Veil::THUMB),
            (false, true) => palette(cx).veil(Veil::WELL),
            (false, false) => parallax::gpui::transparent_black(),
        })
        .on_hover(on_hover)
        .on_click(move |_, window, cx| {
            view.update(cx, |this, cx| {
                this.move_cursor_to(DocPos::at(block, 0), false, None, window, cx);
                window.focus(&this.doc_focus, cx);
                cx.notify();
            });
        })
        .child(div().min_w_0().truncate().child(text))
        .transition(Props::COLORS, motion::hover())
        .animate(SharedString::from(format!("nav-outline-in-{block}")))
        .add_effects(row_in(index));
    ui::ctx_menu(
        SharedString::from(format!("nav-outline-ctx-{block}")),
        "Heading",
        row,
        vec![MenuItem::new(format!("Go to {heading_text}")).on_select(move |window, cx| {
            v_ctx.update(cx, |this, cx| {
                this.move_cursor_to(DocPos::at(block, 0), false, None, window, cx);
                window.focus(&this.doc_focus, cx);
                cx.notify();
            });
        })],
    )
    .into_any_element()
}

impl Render for EditorShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Ok(theme) = Theme::try_global(cx) else {
            return div().child("Theme not initialized").into_any_element();
        };
        let theme_background = theme.colors.background;
        let ink = theme.colors.foreground;
        let ring = theme.size.focus_ring_width;
        let violet: Hsla = palette(cx).violet_h();

        // 1. The client-side frame: inset and corner radii follow tiling, so OS blur and shadow match.
        let (csd_inset, win_radii, framed_csd, resize_edges) = match window.window_decorations() {
            Decorations::Client { tiling } if !window.is_maximized() && !window.is_fullscreen() => {
                let r = px(Grid::WINDOW_RADIUS);
                let z = px(0.);
                let is_tiled = tiling.top || tiling.bottom || tiling.left || tiling.right;
                let radii = Corners {
                    top_left: if tiling.top || tiling.left { z } else { r },
                    top_right: if tiling.top || tiling.right { z } else { r },
                    bottom_right: if tiling.bottom || tiling.right { z } else { r },
                    bottom_left: if tiling.bottom || tiling.left { z } else { r },
                };
                let inset = if is_tiled { z } else { px(Grid::CSD_INSET) };
                (inset, radii, !is_tiled, window.is_resizable().then_some(tiling))
            }
            _ => (px(0.), Corners::all(px(0.)), false, None),
        };
        if window.client_inset() != Some(csd_inset) {
            window.set_client_inset(csd_inset);
        }
        window.set_client_corner_radii(win_radii);

        // 2. The desk the docked glass leaves: the inspector's width follows the seam 1:1 while held and
        //    moves (260ms) otherwise; the page re-centres with it, and Fit grows the page to fill it.
        //    The layout mode follows the window width; crossing into Compact shuts the panels and
        //    caps their widths so a phone keeps most of its desk for the page.
        let viewport_w = window.viewport_size().width.as_f32() - csd_inset.as_f32() * 2.;
        self.viewport_w = viewport_w;
        self.viewport_h = window.viewport_size().height.as_f32() - csd_inset.as_f32() * 2.;
        let mode = LayoutMode::from_width(viewport_w);
        self.apply_layout_transition(mode);
        let seam_held = matches!(self.seam_state, InspectorSeamState::Dragging { .. });
        let inspector_cap = if mode.bar_overflow() { (viewport_w * 0.85).max(Grid::INSPECTOR_MIN_W) } else { f32::MAX };
        let inspector_target_w = self.inspector_width.min(inspector_cap);
        let shown_inspector_w = if seam_held {
            inspector_target_w
        } else {
            self.inspector_width_anim.animate(inspector_target_w, move_transition(), window, cx)
        };
        let nav_w = if mode.bar_overflow() { Grid::NAV_W.min((viewport_w * 0.6).max(Grid::U * 30.)) } else { Grid::NAV_W };
        let nav_tab = self.navigator.shown();
        let inspector_mode = self.inspector.shown();
        let left_target = if nav_tab.is_some() { nav_w } else { 0. };
        let right_target = if inspector_mode.is_some() { inspector_target_w } else { 0. };
        let left_inset = window.animated("canvas-left-inset", left_target, move_transition(), cx);
        let right_inset = if seam_held {
            right_target
        } else {
            window.animated("canvas-right-inset", right_target, move_transition(), cx)
        };
        let stage = self.anchors.stage.get();
        let stage_w = if stage.size.width > px(0.) {
            stage.size.width.as_f32()
        } else {
            window.viewport_size().width.as_f32() - csd_inset.as_f32() * 2.
        };
        let target_scale = self.zoom.scale(stage_w - left_target - right_target, self.document.page_setup.width_pt);
        let scale = if seam_held {
            target_scale
        } else {
            window.animated("canvas-scale", target_scale, move_transition(), cx)
        };
        let scale = (scale * 100.).round() / 100.;

        // 3. The figure's flight.
        let figure_target = |layout: &DocumentLayout, block: usize| {
            layout.rows.iter().find_map(|r| match (&r.kind, r.block_idx == block) {
                (VisualRowKind::Image { image_bounds, .. }, true) => Some(*image_bounds),
                _ => None,
            })
        };
        let mut flight_frame = None;
        let mut landed_frame = None;
        match self.figure_flight.as_mut() {
            Some(FigureFlight::Flying { block_idx, visual, from_bounds, progress }) => {
                let p = progress.animate(1.0, timing(ARC_MS, motion::LINEAR), window, cx);
                let block = *block_idx;
                if progress.phase() == Phase::Ended {
                    self.figure_flight = Some(FigureFlight::Landed { block_idx: block, ring: Implicit::new(0.0) });
                } else if let Some(to) = figure_target(&self.doc_layout, block) {
                    flight_frame = Some((block, *visual, arc_bounds(*from_bounds, to, p)));
                }
            }
            Some(FigureFlight::Landed { block_idx, ring }) => {
                let p = ring.animate(1.0, timing(PULSE_MS, motion::LINEAR), window, cx);
                if ring.phase() == Phase::Ended {
                    self.figure_flight = None;
                } else if let Some(at) = figure_target(&self.doc_layout, *block_idx) {
                    landed_frame = Some((at, p));
                }
            }
            None => {}
        }
        let hidden_flight_block = flight_frame.map(|(block, _, _)| block);

        // 4. The paper, a cached view repainted only when what it shows changes.
        let is_doc_focused = self.doc_focus.is_focused(window);
        let (sel_start, sel_end) = self.ordered_selection();
        let staging_open = matches!(self.image_staging, ImageStagingState::Staging { .. });
        let cached_source = self
            .layout_source
            .as_ref()
            .filter(|(doc, dpi)| **doc == self.document && *dpi == window.scale_factor());
        if cached_source.is_none() {
            self.document_counts = self.document.word_and_char_count();
        }
        let canvas_document =
            cached_source.map(|(doc, _)| doc.clone()).unwrap_or_else(|| Rc::new(self.document.clone()));
        let cached_layout = cached_source.filter(|_| self.doc_layout.scale == scale).map(|_| self.doc_layout.clone());
        // The canvas scroll view keeps its focus ring's width inside its edges; the insets are the canvas's.
        let insets = ((px(left_inset) - ring).max(px(0.)), (px(right_inset) - ring).max(px(0.)));
        let paper_canvas = DocumentCanvas {
            shell: cx.entity().clone(),
            focus_handle: self.doc_focus.clone(),
            document: canvas_document,
            cached_layout: cached_layout.clone(),
            fonts: self.fonts.clone(),
            scale,
            insets,
            hidden_flight_block,
            edit_target: self.edit_target,
            band_caret: self.band_caret,
            hovered_band: self.hovered_band,
            show_caret: is_doc_focused,
            sel_start,
            sel_end,
            selection_color: violet.opacity(0.28),
            caret_color: violet,
            find_matches: match &self.find {
                FindState::Open { matches, current } => (matches.clone(), *current),
                FindState::Closed => (Rc::from([]), None),
            },
            diagnostics: self.diagnostics.clone(),
            speaking_range: match &self.speech_state {
                SpeechState::Speaking { start, end } => Some((*start, *end)),
                _ => None,
            },
        };
        let paper_view =
            window.use_keyed_state("cached-document-paper", cx, |_, _| editor::PaperView(paper_canvas.clone()));
        // A pending caret reveal needs a prepaint even when nothing visible changed.
        let changed =
            !paper_view.read(cx).0.same_paint_inputs(&paper_canvas) || self.caret_reveal == CaretReveal::Pending;
        paper_view.update(cx, |view, cx| {
            view.0 = paper_canvas;
            if changed {
                cx.notify();
            }
        });
        let paper = match cached_layout.as_ref().and_then(|layout| layout.pages.last().map(|page| (layout, page))) {
            Some((layout, page)) => {
                let height = page.sheet_bounds.bottom() - layout.bounds.top() + px(Grid::CANVAS_BOTTOM_PAD);
                let width = insets.0 + page.sheet_bounds.size.width + px(Grid::PAGE_GUTTER * 2.) + insets.1;
                paper_view
                    .cached(parallax::gpui::StyleRefinement::default().w_full().min_w(width).h(height))
                    .into_any_element()
            }
            None => paper_view.into_any_element(),
        };

        // 5. The bar: a cached view of its own.
        let title = self.document.title.clone();
        let title_w = {
            // An empty title shows the "Untitled" placeholder: measure what is actually drawn,
            // or the name squeezes into the 40px minimum and truncates to "Unt…".
            let shown = if title.trim().is_empty() { "Untitled".to_string() } else { title.clone() };
            let font = Font { family: self.fonts.sans.clone(), weight: GpuiFontWeight::MEDIUM, ..Default::default() };
            let run = TextRun { len: shown.len(), font, color: ink, background_color: None, underline: None, strikethrough: None };
            let shaped = window
                .text_system()
                .shape_line(SharedString::from(shown), px(Grid::TEXT_LABEL * cx.text_scale_factor()), &[run], None);
            (shaped.width.as_f32() + Grid::U * 5.).clamp(Grid::U * 10., Grid::U * 70.)
        };
        let bar_state = BarState {
            labels: mode.labels(),
            overflow: mode.bar_overflow(),
            title_collapsed: self.title_field.read(cx).selection().is_collapsed(),
            clipboard_empty: !clipboard_has_content(cx),
            navigator_open: nav_tab.is_some(),
            inspector: inspector_mode,
            staging_open,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            status: self.save_status_meta(cx),
            saves: self.saves,
            title_w,
        };
        let owner = cx.entity();
        let bar = window.use_keyed_state("command-bar-view", cx, |_, _| Bar { owner, state: bar_state.clone() });
        if bar.read(cx).state != bar_state {
            bar.update(cx, |bar, cx| {
                bar.state = bar_state;
                cx.notify();
            });
        }
        let bar = bar.cached(
            parallax::gpui::StyleRefinement::default().absolute().top_0().left_0().right_0().h(px(Grid::BAR_HEIGHT)),
        );

        // 6. Docked navigator and inspector: they slide in from their window edge and back out to it.
        let current_page = self.current_page();
        let mut navigator = Presence::new(
            "navigator-presence",
            div().absolute().top(px(Grid::BAR_HEIGHT)).bottom_0().left_0(),
        )
        .entering(panel_in(-nav_w))
        .exiting(panel_out(-nav_w));
        if let Some(tab) = nav_tab {
            let nav = self.render_navigator(tab, current_page, nav_w, cx);
            let nav = Rc::new(Cell::new(Some(nav)));
            navigator = navigator.child("navigator", move |_, _| nav.take().unwrap_or_else(|| div().into_any_element()));
        }

        let mut inspector_panel = Presence::new(
            "inspector-presence",
            div().absolute().top(px(Grid::BAR_HEIGHT)).bottom_0().right_0(),
        )
        .entering(panel_in(shown_inspector_w))
        .exiting(panel_out(shown_inspector_w));
        if inspector_mode.is_some() {
            let content = self.inspector_content.clone();
            let seam_state = self.seam_state;
            let view = cx.entity();
            inspector_panel = inspector_panel.child("inspector", move |window, cx| {
                let (v_down, v_hover) = (view.clone(), view.clone());
                // `.seam`: 8px of grip over the glass's edge; its 2px line shows on hover, violet while held.
                let line = match seam_state {
                    InspectorSeamState::Idle => parallax::gpui::transparent_black(),
                    InspectorSeamState::Hovered => palette(cx).veil(Veil::THUMB),
                    InspectorSeamState::Dragging { .. } => palette(cx).violet_h(),
                };
                let seam_focus = window
                    .use_keyed_state("inspector-seam-focus", cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone();
                let v_key = view.clone();
                let v_touch = v_down.clone();
                let seam = div()
                    .id("inspector-resize-seam")
                    .role(parallax::gpui::Role::Splitter)
                    .aria_label("Resize inspector")
                    .track_focus(&seam_focus)
                    .on_key_down(move |e: &KeyDownEvent, _, cx| {
                        let delta = match e.keystroke.key.as_str() {
                            "left" => 8.,
                            "right" => -8.,
                            _ => return,
                        };
                        v_key.update(cx, |s, cx| {
                            s.inspector_width =
                                (s.inspector_width + delta).clamp(Grid::INSPECTOR_MIN_W, Grid::INSPECTOR_MAX_W);
                            cx.notify();
                        });
                    })
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-Grid::U))
                    .w(px(Grid::U * 2.))
                    .cursor_ew_resize()
                    .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        v_down.update(cx, |s, cx| {
                            s.seam_state = InspectorSeamState::Dragging {
                                start_x: event.position.x.as_f32(),
                                start_width: s.inspector_width,
                            };
                            cx.notify();
                        });
                    })
                    // A finger drags the seam too: down starts, moves follow 1:1 (rubber past the
                    // limits), up or cancel settles. The shell's own touch handler catches moves
                    // that travel off the 8px grip.
                    .on_touch(move |event: &TouchEvent, _, cx| {
                        v_touch.update(cx, |s, cx| {
                            match event.phase {
                                TouchPhase::Started => {
                                    s.seam_state = InspectorSeamState::Dragging {
                                        start_x: event.position.x.as_f32(),
                                        start_width: s.inspector_width,
                                    };
                                }
                                TouchPhase::Moved => {
                                    if let InspectorSeamState::Dragging { start_x, start_width } = s.seam_state {
                                        let raw_w = start_width + (start_x - event.position.x.as_f32());
                                        let banded = rubber(raw_w, Grid::INSPECTOR_MIN_W, Grid::INSPECTOR_MAX_W);
                                        s.inspector_width = banded;
                                        s.inspector_width_anim = Implicit::new(banded);
                                    }
                                }
                                TouchPhase::Ended | TouchPhase::Cancelled => s.release_drag(cx),
                            }
                            cx.notify();
                        });
                    })
                    .on_hover(move |hovered: &bool, _, cx| {
                        v_hover.update(cx, |s, cx| {
                            if !matches!(s.seam_state, InspectorSeamState::Dragging { .. }) {
                                s.seam_state = if *hovered { InspectorSeamState::Hovered } else { InspectorSeamState::Idle };
                                cx.notify();
                            }
                        });
                    })
                    .child(
                        div()
                            .id("inspector-seam-line")
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(Grid::U - 1.))
                            .w(px(2.))
                            .bg(line)
                            .transition(Props::COLORS, motion::hover()),
                    );
                glass(div(), cx, palette(cx).chrome_glass, GlassEdge::Left)
                    .occlude()
                    .relative()
                    .w(px(shown_inspector_w))
                    .h_full()
                    .child(content.clone().cached(parallax::gpui::StyleRefinement::default().size_full()))
                    .child(seam)
                    .into_any_element()
            });
        }

        // 7. Floating glass: the page counter, the selection bar, the figure sheet and the find bar.
        let (word_count, _) = self.document_counts;
        // The insets animate, and the stage anchor lags a resize by a frame: in Compact the HUD
        // ignores the insets entirely and centres on the (current) viewport, so even the first
        // frame after a shrink to phone width is already in place. Wider modes clamp to the
        // viewport for the same reason. And when the docked panels (opened by hand on a phone)
        // leave no room for the pill, it hides rather than sliding under their glass.
        let (hud_left, hud_right) = if mode.bar_overflow() {
            (0., 0.)
        } else {
            let left = left_inset.min(viewport_w / 2.);
            (left, right_inset.min((viewport_w - left).max(0.)))
        };
        let hud_room = viewport_w - left_target - right_target >= 240.;
        let hud = if hud_room {
            div()
                .absolute()
                .bottom(px(Grid::U * 3.))
                .left(px(hud_left))
                .right(px(hud_right))
                .flex()
                .justify_center()
                .child(self.render_hud(scale, current_page, word_count, cx))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        // `.selbar` sits a gap above the selection; where that would run under the bar or the find bar,
        // it sits a gap below instead, and grows from the side that faces the selection. Overlay
        // geometry reads the live viewport width and (in Compact) the inset targets, never the
        // lagging animated insets or the stage anchor: both trail a resize by a frame.
        let right_live = if mode.bar_overflow() { right_target } else { right_inset };
        // The find bar fits the free desk between the panels, never under either of them.
        let find_w_live = find::FIND_W.min((self.free_desk_w(viewport_w) - Grid::FLOAT_GAP * 2.).max(Grid::U * 20.));
        let find_rect = matches!(self.find, FindState::Open { .. }).then(|| {
            Bounds::new(
                point(
                    px(viewport_w - right_live - Grid::FLOAT_GAP - find_w_live),
                    px(Grid::BAR_HEIGHT + Grid::FLOAT_GAP),
                ),
                size(px(find_w_live), px(self.find_h())),
            )
        });
        let selbar_at = (self.edit_target == EditTarget::Body && sel_start < sel_end && stage.size.width > px(0.))
            .then(|| {
                let (a, b) = (self.doc_layout.caret_bounds(sel_start), self.doc_layout.caret_bounds(sel_end));
                let x = if a.top() == b.top() {
                    (a.left() + b.right()) / 2.
                } else {
                    self.doc_layout.pages.get(self.caret_page()).map_or(a.left(), |p| p.body_bounds.center().x)
                };
                // The bar's real size at this touch scale: buttons are the theme's scaled
                // Small height, at least the scaled minimum target wide.
                let sel_h = Grid::CONTROL_H * self.touch_scale + Grid::U * 2.;
                let sel_w = 6. * Grid::CONTROL_H.max((Grid::MIN_TARGET * self.touch_scale).min(Grid::CONTROL_BAR_H))
                    + 2. * 5.
                    + Grid::U * 2.;
                let x = (x - stage.left()).clamp(px(SELBAR_EDGE), (px(viewport_w) - px(SELBAR_EDGE)).max(px(SELBAR_EDGE)));
                let left = x - px(sel_w / 2.);
                let above = a.top() - stage.top() - px(Grid::FLOAT_GAP + sel_h);
                let clear = |top: Pixels| {
                    let rect = Bounds::new(point(left, top), size(px(sel_w), px(sel_h)));
                    top >= px(Grid::BAR_HEIGHT + Grid::FLOAT_GAP) && find_rect.is_none_or(|f| !f.intersects(&rect))
                };
                // Above the selection, else below it, else below the find bar — the first spot
                // clear of the bar and the find bar. (A selection under the find bar has no
                // clear above/below: below-the-selection still overlaps the find bar's foot.)
                let below_sel = b.bottom() - stage.top() + px(Grid::FLOAT_GAP);
                let below_find = find_rect.map(|f| f.origin.y + f.size.height + px(Grid::FLOAT_GAP));
                let spots = [(above, anchor(0.5, 1.)), (below_sel, anchor(0.5, 0.))];
                match spots.iter().find(|(top, _)| clear(*top)) {
                    Some(&(top, from)) => (point(left, top), from),
                    None => (point(left, below_find.unwrap_or(below_sel)), anchor(0.5, 0.)),
                }
            });
        let grow_from = selbar_at.map_or(anchor(0.5, 1.), |(_, from)| from);
        let selbar_at = selbar_at.map(|(at, _)| at);
        let selbar_presence = Presence::new("selbar-presence", div().absolute().inset_0())
            .entering(pop_in(grow_from))
            .exiting(pop_out(grow_from));
        let selbar_presence = match selbar_at {
            Some(at) => {
                let bar = self.render_selbar(cx);
                let bar = Rc::new(Cell::new(Some(bar)));
                selbar_presence.child("selbar", move |_, _| {
                    div()
                        .absolute()
                        .left(at.x)
                        .top(at.y)
                        .child(bar.take().unwrap_or_else(|| div().into_any_element()))
                        .into_any_element()
                })
            }
            None => selbar_presence,
        };

        let figure_button = self.anchors.figure_button.get();
        // Centred under its button, but never past either edge of the free desk between the
        // docked panels (a phone desk is narrower than the sheet's desktop width, which the
        // sheet itself also clamps to fit).
        let (desk_left, free_w) = self.desk_edges(viewport_w);
        let sheet_w_eff = Grid::STAGING_W.min((free_w - Grid::FLOAT_GAP * 2.).max(Grid::U * 20.));
        let sheet_right_limit = (px(desk_left + free_w - sheet_w_eff - Grid::FLOAT_GAP)).max(px(desk_left + Grid::FLOAT_GAP));
        let sheet_left = (figure_button.center().x - stage.left() - px(sheet_w_eff / 2.))
            .max(px(desk_left + Grid::FLOAT_GAP))
            .min(sheet_right_limit);
        let mut staging = Presence::new(
            "image-staging-presence",
            div().absolute().top(px(Grid::BAR_HEIGHT + Grid::FLOAT_GAP)).left(sheet_left),
        )
        .entering(pop_in(anchor(0.5, 0.)))
        .exiting(pop_out(anchor(0.5, 0.)));
        if staging_open {
            let snapshot = self.image_staging.clone();
            let view = cx.entity();
            let page = self.caret_page();
            let page_budget = self.empty_page_budget();
            let anchors = self.anchors.clone();
            staging = staging.child("staging-sheet", move |window, cx| {
                inspector::render_image_staging_panel(&snapshot, page, page_budget, anchors.clone(), view.clone(), window, cx)
            });
        }

        // The find bar grows from its top-right corner over the desk (Presence, like the
        // selection bar and figure sheet) instead of teleporting in.
        let mut find_presence = Presence::new(
            "find-presence",
            div()
                .absolute()
                .top(px(Grid::BAR_HEIGHT + Grid::FLOAT_GAP))
                .right(px(right_live + Grid::FLOAT_GAP)),
        )
        .entering(pop_in(anchor(1., 0.)))
        .exiting(pop_out(anchor(1., 0.)));
        if matches!(self.find, FindState::Open { .. }) {
            let bar = self.render_find_bar(cx).map(|b| b.into_any_element());
            let bar = Rc::new(Cell::new(bar));
            find_presence = find_presence.child("find-bar", move |_, _| {
                bar.take().unwrap_or_else(|| div().into_any_element())
            });
        }

        // 8. The figure's flight onto the page and its landing pulse, painted over everything.
        let mint = palette(cx).mint;
        let overlay = (flight_frame.is_some() || landed_frame.is_some()).then(|| {
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    if let Some((_, visual, at)) = flight_frame {
                        window.paint_drop_shadows(at, Corners::all(px(4.)), parallax::gpui::CornerShape::Circular, &theme::float_shadows());
                        paint_vector_figure(at, visual, window);
                    }
                    if let Some((at, p)) = landed_frame {
                        let (spread, alpha) = pulse(p);
                        window.paint_quad(parallax::gpui::quad(
                            at.dilate(px(spread)),
                            Corners::all(px(4. + spread)),
                            parallax::gpui::transparent_black(),
                            parallax::gpui::Edges::all(px(spread)),
                            rgb(mint).opacity(alpha),
                            parallax::gpui::BorderStyle::Solid,
                        ));
                    }
                },
            )
            .absolute()
            .inset_0()
        });

        let anchors = self.anchors.clone();
        let drag_held = self.is_dragging || matches!(self.seam_state, InspectorSeamState::Dragging { .. });
        let drag_view = cx.entity();
        let shell_radius = if framed_csd { Grid::WINDOW_RADIUS } else { 0.0 };
        let inner_shell = div()
            .id("editor-shell")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme_background)
            .font_family(self.fonts.sans.clone())
            // Raw chrome text honours the OS text scale (widget labels typeset-scale already);
            // at the default scale of 1.0 this is exactly Grid::TEXT_LABEL.
            .text_size(px(Grid::TEXT_LABEL * cx.text_scale_factor()))
            .text_color(ink)
            // A held drag (the seam, a text selection) follows the pointer over the chrome too, which
            // keeps the shell from counting as hovered: the window hears its moves and its release.
            .when(!drag_held, |d| {
                d.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    this.handle_mouse_move(event, window, cx);
                }))
            })
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.release_drag(cx)))
            // Touch drags that started on the seam but travelled off its grip land here: follow
            // the finger while held, settle on release or cancel. Other touches pass through.
            .on_touch(cx.listener(|this, event: &TouchEvent, _, cx| {
                if let InspectorSeamState::Dragging { start_x, start_width } = this.seam_state {
                    match event.phase {
                        TouchPhase::Moved => {
                            let raw_w = start_width + (start_x - event.position.x.as_f32());
                            let banded = rubber(raw_w, Grid::INSPECTOR_MIN_W, Grid::INSPECTOR_MAX_W);
                            this.inspector_width = banded;
                            this.inspector_width_anim = Implicit::new(banded);
                            cx.notify();
                        }
                        TouchPhase::Ended | TouchPhase::Cancelled => this.release_drag(cx),
                        TouchPhase::Started => {}
                    }
                }
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        if !drag_held {
                            return;
                        }
                        let (moved, released) = (drag_view.clone(), drag_view.clone());
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if phase.bubble() {
                                // A release the window never saw ends the drag at the next plain move.
                                moved.update(cx, |this, cx| match e.dragging() {
                                    true => this.handle_mouse_move(e, window, cx),
                                    false => this.release_drag(cx),
                                });
                            }
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase.bubble() {
                                released.update(cx, |this, cx| this.release_drag(cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &FindNext, window, cx| this.step_find(true, window, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, window, cx| this.step_find(false, window, cx)))
            .on_action(cx.listener(|this, _: &Undo, window, cx| this.step_history(true, window, cx)))
            .on_action(cx.listener(|this, _: &Redo, window, cx| this.step_history(false, window, cx)))
            .on_action(cx.listener(|this, _: &OpenDocumentCopy, window, cx| menus::pick_document(this.vault.clone(), window, cx)))
            .on_action(cx.listener(|this, _: &ExportDocument, window, cx| this.export(menus::Export::Document, window, cx)))
            .on_action(cx.listener(|this, _: &ExportText, window, cx| this.export(menus::Export::Rendered(ExportFormat::PlainText), window, cx)))
            .on_action(cx.listener(|this, _: &ExportMarkdown, window, cx| this.export(menus::Export::Rendered(ExportFormat::Markdown), window, cx)))
            .on_action(cx.listener(|this, _: &ExportHtml, window, cx| this.export(menus::Export::Rendered(ExportFormat::Html), window, cx)))
            .on_action(cx.listener(|this, _: &ExportPdf, window, cx| this.export(menus::Export::Binary(menus::BinaryExport::Pdf), window, cx)))
            .on_action(cx.listener(|this, _: &ExportDocx, window, cx| this.export(menus::Export::Binary(menus::BinaryExport::Docx), window, cx)))
            .on_action(cx.listener(|this, _: &ImportPdf, window, cx| menus::pick_import(this.vault.clone(), menus::ImportKind::Pdf, window, cx)))
            .on_action(cx.listener(|this, _: &ImportDocx, window, cx| menus::pick_import(this.vault.clone(), menus::ImportKind::Docx, window, cx)))
            .on_action(cx.listener(|this, _: &ImportPages, window, cx| menus::pick_import(this.vault.clone(), menus::ImportKind::Pages, window, cx)))
            .on_action(cx.listener(|this, _: &ImportHtml, window, cx| menus::pick_import(this.vault.clone(), menus::ImportKind::Html, window, cx)))
            .on_action(cx.listener(|this, _: &ImportImageFile, window, cx| this.pick_image_file(window, cx)))
            .on_action(cx.listener(|this, _: &ShowVault, window, cx| {
                if !menus::reveal_allowed(cx) {
                    return;
                }
                match &this.vault {
                    Some(vault) => cx.reveal_path(&vault.root().join("documents")),
                    None => menus::show_error("Document vault unavailable", "The vault directory could not be opened.".into(), window, cx),
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                this.inspector = this.inspector.toggled();
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &FullScreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &ZoomWindow, window, _| window.zoom_window()))
            .on_action(cx.listener(|this, _: &SaveDocument, _, cx| this.flush_save(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                if this.editing_band() || this.in_text_field(window, cx) {
                    return;
                }
                if !this.document.blocks.is_empty() {
                    this.edit_target = EditTarget::Body;
                    this.sel_anchor = DocPos::default();
                    this.sel_head = this.document.end_pos(this.document.blocks.len() - 1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CopySelection, window, cx| this.copy_selection(window, cx)))
            .on_action(cx.listener(|this, _: &CutSelection, window, cx| this.cut_selection(window, cx)))
            .on_action(cx.listener(|this, _: &PasteClipboard, window, cx| this.paste_clipboard(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleBold, window, cx| this.toggle_format_on_active(FormatFlag::Bold, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleItalic, window, cx| this.toggle_format_on_active(FormatFlag::Italic, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleUnderline, window, cx| this.toggle_format_on_active(FormatFlag::Underline, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleStrikethrough, window, cx| this.toggle_format_on_active(FormatFlag::Strikethrough, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleInlineCode, window, cx| this.toggle_format_on_active(FormatFlag::InlineCode, window, cx)))
            .on_action(cx.listener(|this, _: &ApplyHeading1, window, cx| this.select_and_apply_style(StyleId::new("heading-1"), window, cx)))
            .on_action(cx.listener(|this, _: &ApplyHeading2, window, cx| this.select_and_apply_style(StyleId::new("heading-2"), window, cx)))
            .on_action(cx.listener(|this, _: &ApplyHeading3, window, cx| this.select_and_apply_style(StyleId::new("heading-3"), window, cx)))
            .on_action(cx.listener(|this, _: &ApplyBody, window, cx| this.select_and_apply_style(StyleId::new("body"), window, cx)))
            .on_action(cx.listener(|this, _: &EditorUp, window, cx| this.nav_vertical(-1, false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorDown, window, cx| this.nav_vertical(1, false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorSelectUp, window, cx| this.nav_vertical(-1, true, window, cx)))
            .on_action(cx.listener(|this, _: &EditorSelectDown, window, cx| this.nav_vertical(1, true, window, cx)))
            .on_action(cx.listener(|this, _: &EditorHome, window, cx| this.nav_line_edge(false, false, false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorEnd, window, cx| this.nav_line_edge(true, false, false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorSelectHome, window, cx| this.nav_line_edge(false, false, true, window, cx)))
            .on_action(cx.listener(|this, _: &EditorSelectEnd, window, cx| this.nav_line_edge(true, false, true, window, cx)))
            .on_action(cx.listener(|this, _: &EditorDocHome, window, cx| this.nav_line_edge(false, true, false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorDocEnd, window, cx| this.nav_line_edge(true, true, false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorTab, window, cx| this.handle_tab(false, window, cx)))
            .on_action(cx.listener(|this, _: &EditorShiftTab, window, cx| this.handle_tab(true, window, cx)))
            .child(canvas(move |b, _, _| anchors.stage.set(b), |_, _, _, _| {}).absolute().inset_0())
            // The desk: the canvas runs under the bar and the docked panels. The context menu
            // wraps the ScrollView INSIDE the desk div: around the desk itself its wrapper
            // would collapse (its only child is absolute, and GPUI absolutes size against
            // their parent), taking the canvas hit area with it.
            .child(
                div().absolute().inset_0().child(
                    ScrollView::new("canvas-scroll")
                        .size_full()
                        .track_scroll(&self.canvas_scroll)
                        .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
                        .accessibility_label("Paginated document canvas")
                        .child(ui::ctx_menu(
                            "canvas-context",
                            "Document",
                            div()
                                .id("paper-body")
                                .key_context("Editor")
                                .track_focus(&self.doc_focus)
                                .w_full()
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                                    this.handle_key_down(event, window, cx);
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                        this.handle_canvas_mouse_down(event, window, cx);
                                    }),
                                )
                                // Right-click first puts the caret where the pointer is (no drag
                                // follows) — unless the pointer is inside the current selection,
                                // which stays for the menu's Cut/Copy/format actions. Then it
                                // bubbles to the context menu, rebuilt from that state as it opens.
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                        let (start, end) = this.ordered_selection();
                                        let pos = this.doc_layout.pos_for_point(event.position);
                                        let inside = this.edit_target == EditTarget::Body
                                            && start < end
                                            && start <= pos
                                            && pos <= end;
                                        if inside {
                                            this.history.seal();
                                            window.focus(&this.doc_focus, cx);
                                        } else {
                                            this.handle_canvas_point_down(event.position, 1, false, false, window, cx);
                                            this.is_dragging = false;
                                        }
                                        cx.notify();
                                    }),
                                )
                                // A tap puts the caret down where the finger lands, at once —
                                // a click would only arrive once the finger leaves. Drags still
                                // scroll: this handler never stops propagation.
                                .on_touch(cx.listener(|this, event: &TouchEvent, window, cx| {
                                    if event.phase == TouchPhase::Started {
                                        this.handle_canvas_touch_down(event.position, window, cx);
                                    }
                                }))
                                .child(paper),
                            self.canvas_context_items(cx),
                        )),
                ),
            )
            .child(navigator)
            .child(inspector_panel)
            .child(bar)
            .child(hud)
            .child(selbar_presence)
            .child(find_presence)
            .child(staging)
            .children(overlay);

        div()
            .relative()
            .size_full()
            .p(csd_inset)
            .child(
                continuous(div(), shell_radius)
                    .size_full()
                    .overflow_hidden()
                    .bg(theme_background)
                    .when(framed_csd, |el| el.border_1().border_color(palette(cx).veil(palette(cx).chrome_glass.edge)))
                    .flex()
                    .flex_col()
                    .child(div().flex_none().px(px(Grid::BAR_PAD)).child(parallax_system::AppMenuBar::new()))
                    .child(div().relative().flex_1().min_h_0().child(inner_shell)),
            )
            .when_some(resize_edges, |frame, tiled| {
                use parallax::gpui::{CursorStyle as Cursor, ResizeEdge as Edge};
                // Place corners last so they win where horizontal and vertical strips meet.
                let grip = csd_inset.max(px(Grid::U));
                let corner = grip + px(Grid::U);
                let regions = [
                    (Edge::Top, tiled.top, Cursor::ResizeUpDown, div().top_0().left_0().right_0().h(grip)),
                    (Edge::Bottom, tiled.bottom, Cursor::ResizeUpDown, div().bottom_0().left_0().right_0().h(grip)),
                    (Edge::Left, tiled.left, Cursor::ResizeLeftRight, div().left_0().top_0().bottom_0().w(grip)),
                    (Edge::Right, tiled.right, Cursor::ResizeLeftRight, div().right_0().top_0().bottom_0().w(grip)),
                    (Edge::TopLeft, tiled.top || tiled.left, Cursor::ResizeUpLeftDownRight, div().top_0().left_0().size(corner)),
                    (Edge::TopRight, tiled.top || tiled.right, Cursor::ResizeUpRightDownLeft, div().top_0().right_0().size(corner)),
                    (Edge::BottomLeft, tiled.bottom || tiled.left, Cursor::ResizeUpRightDownLeft, div().bottom_0().left_0().size(corner)),
                    (Edge::BottomRight, tiled.bottom || tiled.right, Cursor::ResizeUpLeftDownRight, div().bottom_0().right_0().size(corner)),
                ];
                frame.children(regions.into_iter().filter(|(_, blocked, _, _)| !blocked).map(
                    |(edge, _, cursor, region)| {
                        region.absolute().occlude().cursor(cursor).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.start_window_resize(edge);
                        })
                    },
                ))
            })
            .into_any_element()
    }
}

impl EditorShell {
    /// `Hud`: zoom out, the zoom, zoom in, Fit, then the page being read and the word count.
    fn render_hud(&self, scale: f32, page: usize, words: usize, cx: &mut Context<Self>) -> AnyElement {
        let pct = (scale * 100.).round() as u16;
        let (zoom_out, zoom_in) = (Zoom::step(scale, false), Zoom::step(scale, true));
        let pages = self.doc_layout.page_count();
        fn set_zoom(zoom: Option<Zoom>, cx: &mut Context<EditorShell>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(zoom) = zoom {
                    this.zoom = zoom;
                    // Rescaling around an unchanged scroll offset strands the caret off-screen.
                    this.caret_reveal = CaretReveal::Pending;
                    cx.notify();
                }
            })
        }
        let compact = self.layout_mode == LayoutMode::Compact;
        let pill = float_glass(div(), cx, Grid::MENU_RADIUS)
            .block_mouse_except_scroll()
            .id("page-counter")
            .aria_label("Zoom and page count")
            .h(px(Grid::HUD_HEIGHT))
            .pl(px(Grid::U))
            .pr(px(Grid::U * 3.))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                Btn::new("hud-zoom-out", Kind::Ghost)
                    .icon(IconGlyph::Minus)
                    .title("Zoom out")
                    .disabled(zoom_out.is_none())
                    .on_click(set_zoom(zoom_out, cx)),
            )
            .child(div().w(px(Grid::HUD_ZOOM_W)).flex().justify_center().child(format!("{pct}%")))
            .child(
                Btn::new("hud-zoom-in", Kind::Ghost)
                    .icon(IconGlyph::Plus)
                    .title("Zoom in")
                    .disabled(zoom_in.is_none())
                    .on_click(set_zoom(zoom_in, cx)),
            )
            .child(
                Btn::new("hud-fit", Kind::Ghost)
                    .icon(IconGlyph::Fit)
                    .title("Fit page to window")
                    .on(self.zoom == Zoom::Fit)
                    .on_click(set_zoom(Some(Zoom::Fit), cx)),
            )
            .child(
                div()
                    .ml(px(Grid::U * 2.))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .child(format!("Page {} of {pages}", page + 1))
                    // Compact keeps the page count and drops the word count to fit. By mode, not
                    // by the stage anchor, which lags a resize by a frame. The words slide in
                    // afresh when the mode crosses back instead of teleporting.
                    .when(!compact, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .child(div().mx(px(Grid::U * 2.)).size(px(3.)).rounded_full().bg(palette(cx).ink2_h()))
                                .child(format!("{words} words"))
                                .animate(SharedString::from("hud-words-in"))
                                .add_effects(motion::overlap_in()),
                        )
                    }),
            )
            // A transient note (`Saved snapshot`, `Restored …`, a save or copy error) while it lasts.
            .when_some(self.status_note.clone(), |d, note| {
                d.child(
                    div()
                        .ml(px(Grid::U * 2.))
                        .max_w(px(280.))
                        .flex()
                        .items_center()
                        .child(div().min_w_0().truncate().child(note))
                        .animate(SharedString::from("hud-note-in"))
                        .add_effects(motion::overlap_in()),
                )
            });
        // Right-clicking the pill offers every zoom preset, Fit first.
        let view = cx.entity();
        let preset = |label: String, zoom: Zoom, checked: bool| {
            let v = view.clone();
            MenuItem::radio(label, checked).on_select(move |_, cx| {
                v.update(cx, |this, cx| {
                    this.zoom = zoom;
                    this.caret_reveal = CaretReveal::Pending;
                    cx.notify();
                });
            })
        };
        let mut presets = vec![preset("Fit Page".to_string(), Zoom::Fit, self.zoom == Zoom::Fit)];
        presets.extend(
            Grid::ZOOM_STEPS
                .into_iter()
                .map(|step| preset(format!("{step}%"), Zoom::Percent(step), self.zoom == Zoom::Percent(step))),
        );
        ui::ctx_menu("hud-context", "Zoom", pill, presets).into_any_element()
    }

    /// `SelBar`: bold, italic, underline and strikethrough, inline code and clear, just above the selection.
    fn render_selbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let format = self.effective_typing_format();
        let buttons = SELBAR.map(|(flag, glyph_text, title)| {
            Btn::new(SharedString::from(format!("selbar-{title}")), Kind::Ghost)
                .content(format_glyph(cx, flag, glyph_text, self.fonts.serif.clone()))
                .title(title)
                .on(format.has(flag))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.toggle_format_on_active(flag, window, cx)))
                .into_any_element()
        });
        let bar = float_glass(div(), cx, Grid::MENU_RADIUS)
            .block_mouse_except_scroll()
            .id("selection-bar")
            .role(parallax::gpui::Role::Toolbar)
            .aria_label("Text format")
            .flex()
            .gap(px(2.))
            .p(px(Grid::U))
            .children(buttons)
            .child(
                Btn::new("selbar-code", Kind::Ghost)
                    .icon(IconGlyph::Code)
                    .title("Inline code")
                    .on(format.has(FormatFlag::InlineCode))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_format_on_active(FormatFlag::InlineCode, window, cx)
                    })),
            )
            .child(
                Btn::new("selbar-clear", Kind::Ghost)
                    .icon(IconGlyph::Close)
                    .title("Clear formatting")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.clear_character_overrides(window, cx))),
            );
        // Right-clicking the bar itself offers the same format toggles as checked rows.
        ui::ctx_menu("selbar-context", "Text format", bar, format_context_items(&cx.entity(), &format))
            .into_any_element()
    }
}

fn band_text_mut(doc: &mut Document, slot: BandSlot) -> &mut String {
    let hf = &mut doc.header_footer;
    match slot {
        BandSlot::HeaderLeft => &mut hf.header.left,
        BandSlot::HeaderCenter => &mut hf.header.center,
        BandSlot::HeaderRight => &mut hf.header.right,
        BandSlot::FooterLeft => &mut hf.footer.left,
        BandSlot::FooterCenter => &mut hf.footer.center,
        BandSlot::FooterRight => &mut hf.footer.right,
    }
}

/// `pulse0`'s ring: a box-shadow `spread` wide, unblurred.
fn save_ring(spread: f32, color: Hsla) -> parallax::gpui::BoxShadow {
    parallax::gpui::BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(spread), inset: false }
}

/// `.dots i`: a window control, a quiet veil until the pointer is over the group (`hot`), then its
/// colour, fading between the two.
/// A traffic-light activation: runs on click and on Enter/Space when the dot is focused.
type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

fn traffic_dot(
    id: &'static str,
    hover_hex: u32,
    label: &'static str,
    hot: bool,
    window: &mut Window,
    cx: &mut App,
    on_activate: Activate,
) -> AnyElement {
    let focus = window
        .use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let activate_key = on_activate.clone();
    // The dot stays 12px on the design's 20px pitch (dot + 2u): the hit box is that pitch, so
    // the three targets tile the strip with no dead zones and the circles keep their 8px gap.
    let dot = div()
        .id(id)
        .role(parallax::gpui::Role::Button)
        .aria_label(label)
        .track_focus(&focus)
        .size(px(Grid::TRAFFIC_DOT + Grid::U * 2.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_key_down(move |e: &KeyDownEvent, w, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | " ") {
                activate_key(w, cx);
            }
        })
        .on_click(move |_, w, cx| on_activate(w, cx))
        .child(
            div()
                .id(SharedString::from(format!("{id}-dot")))
                .size(px(Grid::TRAFFIC_DOT))
                .rounded_full()
                .map(|d| if hot { d.bg(rgb(hover_hex)) } else { d.bg(palette(cx).veil(Veil::THUMB)) })
                .transition(Props::COLORS, motion::hover()),
        );
    pressable(id.into(), false, dot, |d| d, window, cx).into_any_element()
}

fn utf8_offset_to_utf16(s: &str, utf8: usize) -> usize {
    let clamped = s.floor_char_boundary(utf8.min(s.len()));
    s[..clamped].encode_utf16().count()
}

fn utf8_range_to_utf16(s: &str, range: Range<usize>) -> Range<usize> {
    utf8_offset_to_utf16(s, range.start)..utf8_offset_to_utf16(s, range.end)
}

fn utf16_offset_to_utf8(s: &str, utf16: usize) -> usize {
    let mut u16_count = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if u16_count >= utf16 {
            return byte_idx;
        }
        u16_count += ch.len_utf16();
    }
    s.len()
}

fn utf16_range_to_utf8(s: &str, range: Range<usize>) -> Range<usize> {
    utf16_offset_to_utf8(s, range.start)..utf16_offset_to_utf8(s, range.end)
}

/// Initializes Parallax widgets, custom Wubble WGSL shaders, keybindings, and `everyword`'s theme.
pub fn launch(cx: &mut App) {
    parallax::widgets::init(cx);
    menus::install(cx);
    register_shaders(cx);

    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("cmd-f", Find, None),
        KeyBinding::new("cmd-g", FindNext, None),
        KeyBinding::new("cmd-shift-g", FindPrevious, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
        KeyBinding::new("cmd-y", Redo, None),
        KeyBinding::new("cmd-s", SaveDocument, None),
        KeyBinding::new("cmd-n", NewDocument, None),
        KeyBinding::new("cmd-o", OpenDocumentCopy, None),
        KeyBinding::new("cmd-shift-s", ExportDocument, None),
        KeyBinding::new("cmd-a", SelectAll, None),
        KeyBinding::new("cmd-c", CopySelection, None),
        KeyBinding::new("cmd-x", CutSelection, None),
        KeyBinding::new("cmd-v", PasteClipboard, None),
        KeyBinding::new("cmd-b", ToggleBold, None),
        KeyBinding::new("cmd-i", ToggleItalic, None),
        KeyBinding::new("cmd-u", ToggleUnderline, None),
        KeyBinding::new("cmd-shift-x", ToggleStrikethrough, None),
        KeyBinding::new("cmd-e", ToggleInlineCode, None),
        KeyBinding::new("cmd-alt-1", ApplyHeading1, None),
        KeyBinding::new("cmd-alt-2", ApplyHeading2, None),
        KeyBinding::new("cmd-alt-3", ApplyHeading3, None),
        KeyBinding::new("cmd-alt-0", ApplyBody, None),
        KeyBinding::new("cmd-q", QuitEditor, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, None),
        KeyBinding::new("ctrl-f", Find, None),
        KeyBinding::new("ctrl-g", FindNext, None),
        KeyBinding::new("ctrl-shift-g", FindPrevious, None),
        KeyBinding::new("f3", FindNext, None),
        KeyBinding::new("shift-f3", FindPrevious, None),
        KeyBinding::new("ctrl-shift-z", Redo, None),
        KeyBinding::new("ctrl-y", Redo, None),
        KeyBinding::new("ctrl-s", SaveDocument, None),
        KeyBinding::new("ctrl-n", NewDocument, None),
        KeyBinding::new("ctrl-o", OpenDocumentCopy, None),
        KeyBinding::new("ctrl-shift-s", ExportDocument, None),
        KeyBinding::new("ctrl-a", SelectAll, None),
        KeyBinding::new("ctrl-c", CopySelection, None),
        KeyBinding::new("ctrl-x", CutSelection, None),
        KeyBinding::new("ctrl-v", PasteClipboard, None),
        KeyBinding::new("ctrl-b", ToggleBold, None),
        KeyBinding::new("ctrl-i", ToggleItalic, None),
        KeyBinding::new("ctrl-u", ToggleUnderline, None),
        KeyBinding::new("ctrl-shift-x", ToggleStrikethrough, None),
        KeyBinding::new("ctrl-e", ToggleInlineCode, None),
        KeyBinding::new("ctrl-alt-1", ApplyHeading1, None),
        KeyBinding::new("ctrl-alt-2", ApplyHeading2, None),
        KeyBinding::new("ctrl-alt-3", ApplyHeading3, None),
        KeyBinding::new("ctrl-alt-0", ApplyBody, None),
        KeyBinding::new("ctrl-q", QuitEditor, None),
    ]);

    // Bind Editor navigation keys at depth `"Editor"` so they win over outer `ScrollView`'s scroll keys!
    cx.bind_keys([
        KeyBinding::new("up", EditorUp, Some("Editor")),
        KeyBinding::new("down", EditorDown, Some("Editor")),
        KeyBinding::new("shift-up", EditorSelectUp, Some("Editor")),
        KeyBinding::new("shift-down", EditorSelectDown, Some("Editor")),
        KeyBinding::new("home", EditorHome, Some("Editor")),
        KeyBinding::new("end", EditorEnd, Some("Editor")),
        KeyBinding::new("shift-home", EditorSelectHome, Some("Editor")),
        KeyBinding::new("shift-end", EditorSelectEnd, Some("Editor")),
        KeyBinding::new("ctrl-home", EditorDocHome, Some("Editor")),
        KeyBinding::new("ctrl-end", EditorDocEnd, Some("Editor")),
        // Deeper than Root's focus-traversal binding: Tab means edit here (indent a list item,
        // step a table cell, insert spaces), not move focus.
        KeyBinding::new("tab", EditorTab, Some("Editor")),
        KeyBinding::new("shift-tab", EditorShiftTab, Some("Editor")),
        KeyBinding::new("cmd-up", EditorDocHome, Some("Editor")),
        KeyBinding::new("cmd-down", EditorDocEnd, Some("Editor")),
        KeyBinding::new("cmd-left", EditorHome, Some("Editor")),
        KeyBinding::new("cmd-right", EditorEnd, Some("Editor")),
    ]);

    // The behaviour row with the device's primary input (touch or pointer) probed once, for density.
    // The theme follows the OS light/dark appearance (`open_document_window` keeps it in step per
    // window); the palette global is what raw chrome reads beside the widgets' theme.
    match parallax::platform::behaviour::device_behaviour() {
        Ok(behaviour) => {
            // `EVERYWORD_APPEARANCE=light|dark` forces an appearance (visual capture; also handy
            // on a misdetecting compositor). Unset follows the OS window appearance.
            let appearance = match std::env::var("EVERYWORD_APPEARANCE").ok().as_deref() {
                Some("light") => {
                    cx.set_window_appearance(Some(parallax::gpui::WindowAppearance::Light));
                    cx.set_global(crate::theme::ForcedAppearance(Some(Appearance::Light)));
                    Appearance::Light
                }
                Some("dark") => {
                    cx.set_window_appearance(Some(parallax::gpui::WindowAppearance::Dark));
                    cx.set_global(crate::theme::ForcedAppearance(Some(Appearance::Dark)));
                    Appearance::Dark
                }
                _ => Appearance::of_window(cx.window_appearance()),
            };
            cx.set_global(ChromeAppearance(appearance));
            cx.set_global(LaunchBehaviour(behaviour));
            everyword_theme(&behaviour, appearance).set(cx);
        }
        Err(error) => log::error!("cannot resolve platform behaviour: {error}"),
    }
    cx.activate(true);
}

/// Builds a rich showcase document (`Table`, `Image`, `Bullets`, `CodeBlock`) for visual verification.
pub fn showcase_document() -> Document {
    let mut doc = Document::new(
        "showcase-notes",
        "Structured Systems Notes",
        everyword_core::StyleSet::assignment_qa_preset(),
    );
    doc.header_footer = everyword_core::HeaderFooter {
        header: everyword_core::ThreeColumnBand {
            left: "Author — 0441891".to_string(),
            center: "Systems Architecture".to_string(),
            right: "Page {page}".to_string(),
        },
        footer: everyword_core::ThreeColumnBand {
            left: "everyword".to_string(),
            center: String::new(),
            right: "Due: Dec 5th, 2026".to_string(),
        },
    };
    let _ = doc.push_paragraph("question", " Specify the stage transition table and register flow.");
    let p_ans = doc
        .push_paragraph(
            "answer",
            "Each stage routes its multiplexer output into D with shared select lines s1 s0:",
        )
        .unwrap_or(everyword_core::BlockId(1));
    let _ = doc.toggle_inline_format(p_ans, 18..40, FormatFlag::Bold);

    let tid = doc.insert_table_after(1, 5, 4, true);
    let table_rows = [
        ["s1 s0", "Mux input", "Source", "Operation"],
        ["0 0", "0", "A_i", "Hold state"],
        ["0 1", "1", "0", "Synchronous clear"],
        ["1 0", "2", "~A_i", "Complement"],
        ["1 1", "3", "I_i", "Parallel load"],
    ];
    for (r, row) in table_rows.iter().enumerate() {
        for (c, val) in row.iter().enumerate() {
            let cell_idx = r * 4 + c;
            let len = doc.blocks[2].cell_text(cell_idx).len();
            let _ = doc.replace_table_cell_range(tid, cell_idx, 0..len, val);
        }
    }

    let _ = doc.insert_image_after(
        2,
        ImageBlock {
            asset_id: "mux-schematic".to_string(),
            alt_text: "Figure 1 — Four-stage 4×1 MUX register".to_string(),
            intrinsic: everyword_core::ImageDimensions {
                width_px: 800,
                height_px: 460,
            },
            display_width_pt: 280.0,
            display_height_pt: 161.0,
            visual: ImageVisualKind::CircuitSchematic,
            align: TextAlign::Left,
            crop: Default::default(),
            page_break_before: false,
            asset_bytes: Vec::new(),
            asset_format: String::new(),
        },
    );

    let _ = doc.push_paragraph("question", " Derive the serial input equations.");
    let _ = doc.push_paragraph("body", "Serial input = x XOR Q (where x is the serial bit)");
    let _ = doc.push_paragraph("body", "Next state D = x + Q across clock edges");
    let b_len = doc.blocks.len();
    for block in &mut doc.blocks[(b_len - 2)..b_len] {
        if let BlockKind::Paragraph { list_override, .. } = &mut block.kind {
            *list_override = Some(ListKind::Bullet);
        }
    }
    let _ = doc.push_code_block(
        "rust",
        "pub fn next_state(x: bool, q: bool) -> (bool, bool) {\n    (x ^ q, x | q) // (serial_in, d_next)\n}",
        true,
    );
    doc
}

/// Opens the primary `everyword` window wrapped in [`Root`] with frosted blurred background.
pub fn open_window(cx: &mut App) {
    let scene = std::env::var("EVERYWORD_SCENE").unwrap_or_default();
    let vault = Vault::default_root().map(Vault::open).transpose();
    let mut recovered_from_journal = false;
    let restored = match &vault {
        // Resume the most recently active document — saved copy or its newer journal,
        // including a never-saved document only its journal survived.
        Ok(Some(storage)) if scene.is_empty() => storage
            .resume_document()
            .map_err(|e| e.to_string())
            .inspect(|document| {
                recovered_from_journal = document.as_ref().is_some_and(|doc| {
                    storage.recoverable_document(&doc.id).ok().flatten().is_some()
                });
            }),
        Err(error) => Err(error.to_string()),
        _ => Ok(None),
    };
    let vault_failed = vault.is_err();
    let (document, error) = match restored {
        Ok(doc) => (doc, None),
        Err(message) => (None, Some(message)),
    };
    let doc = document.unwrap_or_else(|| {
        let mut doc = match scene.as_str() {
                "toc" => {
                    let mut d = Document::new("contents-demo", "Contents Demo", everyword_core::StyleSet::default_presets());
                    let _ = d.push_paragraph("title", "Contents Demo");
                    d.insert_toc_after(0, Default::default());
                    for (style, text) in [
                        ("heading-1", "Alpha — getting started"),
                        ("body", "The opening section explains the layout, pagination and live contents."),
                        ("heading-2", "Beta — details"),
                        ("body", "Nested headings indent in the contents and the navigator alike."),
                        ("heading-1", "Gamma — wrap-up"),
                        ("body", "Clicking a contents line jumps straight to its heading."),
                    ] {
                        let _ = d.push_paragraph(style, text);
                    }
                    d
                }
                "rich" | "staging" | "find" | "more" | "document" => showcase_document(),
                "multipage" => {
                    let mut d = showcase_document();
                    for section in 2..=5 {
                        let _ = d.push_paragraph(
                            "heading-1",
                            format!("Section {section} — Paginated Verification"),
                        );
                        for p in 1..=3 {
                            let _ = d.push_paragraph(
                                "body",
                                format!(
                                    "Paragraph {section}.{p}: Continuous multi-page layout flows lines smoothly from Page 1 onto Page 2 while preserving 3-column headers and footers on every sheet."
                                ),
                            );
                        }
                    }
                    d
                }
                _ => Document::from_template(TemplateKind::Essay),
            };
        if !scene.is_empty() || error.is_some() {
            doc.id = uuid::Uuid::new_v4().to_string();
        }
        if scene == "default" {
            doc.title = "On Structured Writing".to_owned();
        }
        doc
    });
    // Capture scenes (scripts/visual_capture.sh) open the editor in a staged state.
    let setup = move |s: &mut EditorShell, window: &mut Window, cx: &mut Context<EditorShell>| {
        // Recovered journal edits start dirty: the next save commits them, and closing the window
        // saves instead of clearing the journal with the recovered text still only in memory.
        if recovered_from_journal {
            s.note_recovered_session(cx);
        }
        // The showcase scenes start in its first question, so the inspector shows paragraph styling.
        if matches!(scene.as_str(), "rich" | "staging" | "find" | "more" | "document") {
            s.set_caret(DocPos { block_idx: 0, cell_idx: 0, offset: 3 }, window, cx);
        }
        match scene.as_str() {
            "staging" => s.open_image_staging_for_test(ImageVisualKind::CircuitSchematic, window, cx),
            "find" => {
                s.find_query = "the".to_owned();
                s.find_field.update(cx, |f, cx| f.set_text("the", window, cx));
                s.open_find(window, cx);
            }
            "more" => s.format_tab = FormatTab::More,
            "document" => s.inspector = Dock::Open(InspectorMode::Document),
            "multipage" => s.zoom = Zoom::Percent(75),
            _ => {}
        }
    };
    open_document_window(doc, vault.ok().flatten(), error, move |s, window, cx| {
        s.vault_failed_open = vault_failed;
        setup(s, window, cx);
    }, cx);
}

/// Opens an editor window on `document`; `setup` runs on the new editor before its first frame.
/// The window opens asynchronously: a failure is logged when it lands.
fn open_document_window(
    document: Document,
    vault: Option<Vault>,
    error: Option<String>,
    setup: impl FnOnce(&mut EditorShell, &mut Window, &mut Context<EditorShell>) + 'static,
    cx: &mut App,
) {
    let bounds = Bounds::centered(None, size(px(1280.), px(900.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // The OS refuses a smaller drag: the window can no longer be resized out of existence.
        window_min_size: Some(size(px(Grid::WINDOW_MIN_W), px(Grid::WINDOW_MIN_H))),
        is_resizable: true,
        titlebar: Some(TitlebarOptions {
            title: Some("everyword".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        // Follow the OS appearance for this window's lifetime: the widgets read the synced theme,
        // raw chrome reads the palette global (registered first, so it lands before the theme's
        // refresh redraws). A forced appearance (`EVERYWORD_APPEARANCE`) skips the sync entirely.
        let forced = cx
            .try_global::<crate::theme::ForcedAppearance>()
            .and_then(|f| f.0);
        if forced.is_none() {
            window
                .observe_window_appearance(|window, cx| {
                    cx.set_global(ChromeAppearance(Appearance::of_window(window.appearance())));
                })
                .detach();
            if let Some(behaviour) = cx.try_global::<LaunchBehaviour>().map(|b| b.0) {
                Theme::sync_system_appearance(window, cx, move |appearance| {
                    everyword_theme(&behaviour, appearance)
                })
                .detach();
            }
        }
        let shell = cx.new(|cx| {
            let mut s = EditorShell::with_vault(document, vault, window, cx);
            setup(&mut s, window, cx);
            s
        });
        window.activate_window();
        let view = shell.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.can_close(window, cx))
                .unwrap_or(true)
        });
        if let Some(message) = error {
            window.defer(cx, move |window, cx| {
                menus::show_error("Couldn’t restore the last document", message, window, cx)
            });
        }
        cx.new(|cx| Root::new(shell, window, cx))
    })
    .detach_and_log_err(cx);
}

// Android: `launch` once per process, `open_window` once per Activity.
parallax::android_main!(launch, open_window);

/// Fonts the web build embeds: a browser gives GPUI no system fonts, and with none loaded the first text
/// draw panics. Liberation (SIL OFL, `fonts/OFL-Liberation.txt`) is in each of `FontCatalog`'s candidate
/// lists: the serif the document is set in with its bold and italics, the chrome's sans, the code's mono.
/// Noto Sans Symbols 2 (`fonts/OFL-Noto.txt`) is the fallback for the glyphs they lack, such as the
/// select's ▾.
#[cfg(target_family = "wasm")]
const WEB_FONTS: [&[u8]; 8] = [
    include_bytes!("../fonts/LiberationSerif-Regular.ttf"),
    include_bytes!("../fonts/LiberationSerif-Bold.ttf"),
    include_bytes!("../fonts/LiberationSerif-Italic.ttf"),
    include_bytes!("../fonts/LiberationSerif-BoldItalic.ttf"),
    include_bytes!("../fonts/LiberationSans-Regular.ttf"),
    include_bytes!("../fonts/LiberationSans-Bold.ttf"),
    include_bytes!("../fonts/LiberationMono-Regular.ttf"),
    include_bytes!("../fonts/NotoSansSymbols2-Regular.ttf"),
];

/// The web's entry point: wasm-bindgen runs it when the module loads.
#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    parallax::platform::web_init();
    let started = parallax::run(|cx| {
        let fonts = WEB_FONTS.iter().map(|font| (*font).into()).collect();
        match cx.text_system().add_fonts(fonts) {
            Ok(()) => {
                launch(cx);
                open_window(cx);
            }
            Err(error) => log::error!("cannot load the embedded fonts: {error:#}"),
        }
    });
    if let Err(error) = started {
        log::error!("everyword did not start: {error}");
    }
}
