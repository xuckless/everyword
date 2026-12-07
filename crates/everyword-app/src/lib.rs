//! `everyword` application shell — floating coloured-frost glass word processor
//! built on `xuckless/parallax` 0.6 with the `EveryAI CreatorStudio` + `Wubble` design & 20-law motion system.

pub mod editor;
mod icons;
mod inspector;
mod menus;
pub mod motion;
pub mod theme;

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use everyword_core::{
    BlockKind, CharacterStyle, CodeBlock, DocPos, Document, EditHistory, FitOutcome, FontWeight,
    FormatFlag, ImageBlock, ImageStagingEvent, ImageStagingState, ImageVisualKind, ListKind,
    StyleDef, StyleId, TableBlock, TemplateKind, TextAlign, TextFormat, check_image_fit,
    next_word_boundary, prev_word_boundary, transition_image_staging,
};
use everyword_store::{SaveEvent, SaveState, Vault, transition_save_state};
use parallax::gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Corners, Decorations, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight as GpuiFontWeight, Hsla, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba,
    ScrollHandle, SharedString, Subscription, TitlebarOptions, UTF16Selection, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions,
    canvas, div, point, prelude::*, px, rgb, size,
};
use parallax::motion::implicit::Phase;
use parallax::motion::{Chain as _, Effects, Implicit, ImplicitExt as _, Presence, Timing};
use parallax::widgets::color8::to_rgba8;
use parallax::widgets::text_field::{TextField, TextFieldEvent, TextFieldPart};
use parallax::widgets::{
    Button, ButtonVariant, ColorPickerEvent, ColorPickerState, ControlSize, Disclosure, Root,
    ScrollView, ScrollbarMode, Scrollbars, Select, SelectEvent, SelectItem, SelectState, SpinButtonEvent,
    SpinButtonState, Theme,
};

use crate::editor::{
    DocumentCanvas, DocumentLayout, FontCatalog, VisualRowKind, paint_vector_figure, word_range_at,
};
use crate::icons::{IconGlyph, crossfade_icon, vector_icon};
use crate::motion::{
    ARC_FLIGHT_MS, EASE_IN, EASE_OUT, PANEL_IN_MS, PANEL_OUT_MS, PRESS_IN_MS, PRESS_OUT_MS,
    PRESS_SCALE, PULSE_MS, RUBBER_SEAM_K, arc_bounds, entrance_transition,
    move_transition, overlap_enter_effects, overlap_exit_effects, popover_enter_effects,
    popover_exit_effects, rubber_clamp,
};
use crate::theme::{
    ChromeColors, Grid, apply_frost_glass, apply_stage_backdrop, continuous,
    everyword_theme, register_shaders,
};

parallax::gpui::actions!(
    everyword,
    [
        Undo,
        Redo,
        SaveDocument,
        NewDocument,
        OpenDocumentCopy,
        ExportDocument,
        ExportText,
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
        EditorDocEnd
    ]
);

/// Right-side inspector top-level mode (`Format` brush vs `Document` setup).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorMode {
    Format,
    Document,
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
}

/// Explicit focus target inside the document canvas (`Body` flow vs 3-column `Band` cell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    Body,
    Band { page_idx: usize, slot: BandSlot },
}

/// Explicit drag & hover lifecycle for the floating Inspector's resize seam (Laws #14 & #19).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InspectorSeamState {
    Idle,
    Hovered,
    Dragging { start_x: f32, start_width: f32 },
}

/// Explicit confirmation lifecycle for Law #8 (`Pulse to confirm success`) & Law #18 (`Crossfade icons`).
pub(crate) enum SaveFeedback {
    Idle,
    Confirming { ring: Implicit<f32> },
}

/// Explicit arc-flight state for Law #7 (`Arcs for object movement`) & Law #20 (`Reuse the same layoutId`).
pub(crate) struct FigureFlight {
    pub block_idx: usize,
    pub visual: ImageVisualKind,
    pub from_bounds: Bounds<Pixels>,
    pub progress: Implicit<f32>,
}

const ZOOM_LEVELS: [u16; 6] = [75, 100, 125, 150, 175, 200];

const FONT_FACES: [(&str, FontWeight, bool); 6] = [
    ("Regular", FontWeight::Regular, false),
    ("Italic", FontWeight::Regular, true),
    ("Medium", FontWeight::Medium, false),
    ("SemiBold", FontWeight::SemiBold, false),
    ("Bold", FontWeight::Bold, false),
    ("Bold Italic", FontWeight::Bold, true),
];

/// Root view state for an open `everyword` editor window.
pub struct EditorShell {
    pub(crate) document: Document,
    pub(crate) history: EditHistory,
    pub(crate) save_state: SaveState,
    pub(crate) inspector_mode: InspectorMode,
    pub(crate) format_tab: FormatTab,
    pub(crate) inspector_open: bool,
    pub(crate) inspector_width: f32,
    inspector_width_anim: Implicit<f32>,
    seam_state: InspectorSeamState,
    save_feedback: SaveFeedback,
    figure_flight: Option<FigureFlight>,
    pub(crate) spacing_disclosure: Disclosure,
    pub(crate) zoom_percent: u16,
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
    is_dragging: bool,

    editing_title: bool,
    doc_focus: FocusHandle,
    pub(crate) fonts: FontCatalog,
    pub(crate) doc_layout: Rc<DocumentLayout>,
    layout_source: Option<(Rc<Document>, f32)>,
    document_counts: (usize, usize),
    pub(crate) image_staging: ImageStagingState,
    vault: Option<Vault>,
    autosave: Option<parallax::gpui::Task<()>>,
    pub(crate) saved_style_sets: Vec<String>,
    pub(crate) status_note: Option<String>,
    canvas_scroll: ScrollHandle,
    inspector_content: Entity<InspectorContent>,

    // Stateful Parallax widget entities
    title_field: Entity<TextField>,
    zoom_select: Entity<SelectState>,
    pub(crate) font_family_select: Entity<SelectState>,
    pub(crate) font_face_select: Entity<SelectState>,
    pub(crate) font_size_spin: Entity<SpinButtonState>,
    pub(crate) char_style_select: Entity<SelectState>,
    pub(crate) color_picker_state: Entity<ColorPickerState>,
    pub(crate) line_height_spin: Entity<SpinButtonState>,
    pub(crate) space_before_spin: Entity<SpinButtonState>,
    pub(crate) space_after_spin: Entity<SpinButtonState>,
    pub(crate) list_kind_select: Entity<SelectState>,
    pub(crate) next_style_select: Entity<SelectState>,
    pub(crate) indent_pt_spin: Entity<SpinButtonState>,
    pub(crate) padding_pt_spin: Entity<SpinButtonState>,
    pub(crate) margin_top_spin: Entity<SpinButtonState>,
    pub(crate) margin_bottom_spin: Entity<SpinButtonState>,
    pub(crate) margin_side_spin: Entity<SpinButtonState>,
    pub(crate) stage_width_spin: Entity<SpinButtonState>,
    pub(crate) stage_height_spin: Entity<SpinButtonState>,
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
        Self::with_vault(document, Vault::open(Vault::default_root()).ok(), window, cx)
    }

    pub fn with_vault(document: Document, vault: Option<Vault>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fonts = FontCatalog::resolve(cx);
        let initial_pos = document
            .blocks
            .last()
            .map(|b| DocPos::at(document.blocks.len() - 1, b.plain_text().len()))
            .unwrap_or_default();
        let initial_style = document
            .blocks
            .get(initial_pos.block_idx)
            .map(|b| b.style.clone())
            .unwrap_or_else(|| StyleId::new("body"));

        let saved_style_sets = vault
            .as_ref()
            .and_then(|v| v.list_style_sets().ok())
            .unwrap_or_default();

        let mut subs = Vec::new();
        subs.push(cx.on_release(|this, _| {
            if !matches!(this.save_state, SaveState::Saved { .. })
                && let Some(vault) = &this.vault
                && let Err(error) = vault.save_document(&this.document) {
                log::error!("Saving document on close failed: {error}");
            }
        }));
        subs.push(cx.on_app_quit(|this, cx| {
            if !matches!(this.save_state, SaveState::Saved { .. }) {
                this.flush_save(cx);
            }
            async {}
        }));

        // Title inline TextField (32px height, concentric 8px radius, borderless control + violet ring)
        let initial_title = document.title.clone();
        window.set_window_title(&initial_title);
        let title_field = cx.new(|cx| {
            let mut tf = TextField::new("doc-title-field", cx)
                .placeholder("Document title")
                .part(TextFieldPart::Field, |s| {
                    s.bg(rgb(ChromeColors::CONTROL_BG))
                        .rounded(px(Grid::CONTROL_RADIUS))
                        .border_1()
                        .border_color(rgb(ChromeColors::PURPLE))
                        .px(px(10.))
                        .py(px(4.))
                        .h(px(Grid::CONTROL_H))
                })
                .part(TextFieldPart::Input, |s| {
                    s.text_size(px(13.))
                        .font_weight(GpuiFontWeight::MEDIUM)
                        .text_color(rgb(ChromeColors::FOREGROUND))
                });
            tf.set_text(&initial_title, window, cx);
            tf
        });
        subs.push(cx.subscribe_in(
            &title_field,
            window,
            |this, field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Change => {
                    let t = field.read(cx).text().to_string();
                    if !t.trim().is_empty() {
                        window.set_window_title(&t);
                        this.document.title = t;
                        this.mark_dirty(cx);
                    }
                }
                TextFieldEvent::Submit | TextFieldEvent::Blur => {
                    this.editing_title = false;
                    window.focus(&this.doc_focus, cx);
                    cx.notify();
                }
                _ => {}
            },
        ));

        // Zoom Select (`125%` default, matching reference)
        let zoom_items: Vec<SelectItem> = ZOOM_LEVELS
            .iter()
            .map(|z| SelectItem::new(format!("{z}%")))
            .collect();
        let zoom_select = cx.new(|cx| SelectState::new(zoom_items, Some(2), cx));
        subs.push(cx.subscribe_in(
            &zoom_select,
            window,
            |this, _, event: &SelectEvent, window, cx| {
                let SelectEvent::Change(Some(idx)) = event else {
                    return;
                };
                if let Some(&z) = ZOOM_LEVELS.get(*idx) {
                    this.zoom_percent = z;
                    window.focus(&this.doc_focus, cx);
                    cx.notify();
                }
            },
        ));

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

        // Font Face / Weight Select
        let face_items: Vec<SelectItem> = FONT_FACES
            .iter()
            .map(|(label, _, _)| SelectItem::new(*label))
            .collect();
        let font_face_select = cx.new(|cx| SelectState::new(face_items, Some(0), cx));
        subs.push(cx.subscribe_in(
            &font_face_select,
            window,
            |this, _, event: &SelectEvent, window, cx| {
                let SelectEvent::Change(Some(idx)) = event else {
                    return;
                };
                if let Some(&(_, weight, italic)) = FONT_FACES.get(*idx) {
                    this.apply_font_face_choice(weight, italic, window, cx);
                }
            },
        ));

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
                    this.apply_character_style(cs, window, cx);
                }
            },
        ));

        // ColorPicker State
        let color_picker_state = cx.new(|cx| {
            ColorPickerState::new("inspector-text-color", cx).default_value(rgb(0x111827))
        });
        subs.push(cx.subscribe_in(
            &color_picker_state,
            window,
            |this, _, event: &ColorPickerEvent, window, cx| match event {
                ColorPickerEvent::Change(hsla) | ColorPickerEvent::Release(hsla) => {
                    let [r, g, b, _] = to_rgba8(*hsla);
                    let hex = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
                    let record = matches!(event, ColorPickerEvent::Release(_));
                    this.apply_text_color(hex, record, window, cx);
                }
                _ => {}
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
                this.history.record(this.document.clone());
                this.document.page_setup.margins.top_pt = *v as f32;
                this.mark_dirty(cx);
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
                this.history.record(this.document.clone());
                this.document.page_setup.margins.bottom_pt = *v as f32;
                this.mark_dirty(cx);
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
                this.history.record(this.document.clone());
                this.document.page_setup.margins.left_pt = *v as f32;
                this.document.page_setup.margins.right_pt = *v as f32;
                this.mark_dirty(cx);
            },
        ));

        // Image Staging Width & Height SpinButtons
        let stage_width_spin = cx.new(|cx| {
            SpinButtonState::new(360.0, "Staged image width", window, cx)
                .range(40.0, 1200.0)
                .steps(10.0, 40.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &stage_width_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                this.dispatch_image_staging(ImageStagingEvent::SetWidth(*v as f32), window, cx);
            },
        ));

        let stage_height_spin = cx.new(|cx| {
            SpinButtonState::new(200.0, "Staged image height", window, cx)
                .range(24.0, 1200.0)
                .steps(10.0, 40.0)
                .digits(0)
        });
        subs.push(cx.subscribe_in(
            &stage_height_spin,
            window,
            |this, _, event: &SpinButtonEvent, window, cx| {
                let SpinButtonEvent::Change(v) = event else {
                    return;
                };
                this.dispatch_image_staging(ImageStagingEvent::SetHeight(*v as f32), window, cx);
            },
        ));

        let doc_focus = cx.focus_handle();
        window.focus(&doc_focus, cx);

        let owner = cx.entity();
        let inspector_content = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            InspectorContent {
                owner: owner.downgrade(),
                scroll: ScrollHandle::new(),
                width: Grid::INSPECTOR_DEFAULT_W,
            }
        });

        let mut shell = Self {
            document_counts: document.word_and_char_count(),
            document,
            history: EditHistory::new(120),
            save_state: SaveState::Saved { revision: 1 },
            inspector_mode: InspectorMode::Format,
            format_tab: FormatTab::Style,
            inspector_open: true,
            inspector_width: Grid::INSPECTOR_DEFAULT_W,
            inspector_width_anim: Implicit::new(Grid::INSPECTOR_DEFAULT_W),
            seam_state: InspectorSeamState::Idle,
            save_feedback: SaveFeedback::Idle,
            figure_flight: None,
            spacing_disclosure: Disclosure::Expanded,
            zoom_percent: 125,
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
            editing_title: false,
            doc_focus,
            fonts,
            doc_layout: Rc::default(),
            layout_source: None,
            image_staging: ImageStagingState::Closed,
            vault,
            autosave: None,
            saved_style_sets,
            status_note: None,
            canvas_scroll: ScrollHandle::new(),
            inspector_content,
            title_field,
            zoom_select,
            font_family_select,
            font_face_select,
            font_size_spin,
            char_style_select,
            color_picker_state,
            line_height_spin,
            space_before_spin,
            space_after_spin,
            list_kind_select,
            next_style_select,
            indent_pt_spin,
            padding_pt_spin,
            margin_top_spin,
            margin_bottom_spin,
            margin_side_spin,
            stage_width_spin,
            stage_height_spin,
            _widget_subs: subs,
        };
        shell.sync_inspector_widgets(window, cx);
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

    pub fn image_staging(&self) -> &ImageStagingState {
        &self.image_staging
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
        let budget = self.doc_layout.remaining_page_space_pt(self.sel_head, &self.document);
        self.dispatch_image_staging(
            ImageStagingEvent::Open {
                visual,
                caption: "Figure 1 — Four-stage MUX register".to_string(),
                budget,
            },
            window,
            cx,
        );
    }

    pub(crate) fn fallback_body_style(&self) -> StyleDef {
        everyword_core::StyleSet::default_presets()
            .get(&StyleId::new("body"))
            .cloned()
            .unwrap_or(StyleDef {
                id: StyleId::new("body"),
                name: "Body".to_string(),
                built_in: true,
                font_family: "Serif".to_string(),
                font_size_pt: 12.5,
                font_weight: FontWeight::Regular,
                italic: false,
                line_height: 1.5,
                space_before_pt: 0.0,
                space_after_pt: 8.0,
                text_rgb: 0x111827,
                align: TextAlign::Left,
                indent_pt: 0.0,
                list_kind: ListKind::None,
                drop_cap: false,
                next_style: None,
                numbering: None,
                decoration: Default::default(),
            })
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

    /// Synchronizes all stateful Parallax widgets in the Inspector without emitting change events.
    fn sync_inspector_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = self
            .document
            .styles
            .get(&self.selected_style)
            .cloned()
            .unwrap_or_else(|| self.fallback_body_style());
        let fmt = self.effective_typing_format();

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

        // 2. Font Face
        let face_idx = FONT_FACES
            .iter()
            .position(|(_, w, it)| *w == style.font_weight && *it == style.italic)
            .unwrap_or(0);
        self.font_face_select
            .update(cx, |s, cx| s.set_selected_index(Some(face_idx), cx));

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

        let color_hex = fmt.text_rgb.unwrap_or(style.text_rgb);
        self.color_picker_state
            .update(cx, |cp, cx| cp.set_value(rgb(color_hex), cx));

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

        // 7. Document Margins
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

    fn move_cursor_to(
        &mut self,
        pos: DocPos,
        extend_selection: bool,
        keep_preferred_x: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    fn band_text_mut(&mut self, slot: BandSlot) -> &mut String {
        let hf = &mut self.document.header_footer;
        match slot {
            BandSlot::HeaderLeft => &mut hf.header.left,
            BandSlot::HeaderCenter => &mut hf.header.center,
            BandSlot::HeaderRight => &mut hf.header.right,
            BandSlot::FooterLeft => &mut hf.footer.left,
            BandSlot::FooterCenter => &mut hf.footer.center,
            BandSlot::FooterRight => &mut hf.footer.right,
        }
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
        self.editing_title = false;
        window.focus(&self.doc_focus, cx);

        // 1. Check if click landed in a 3-column Header or Footer cell on any page
        if let Some((page_idx, slot)) = self.doc_layout.band_slot_for_point(event.position) {
            self.edit_target = EditTarget::Band { page_idx, slot };
            self.band_caret = self.band_text(slot).len();
            self.is_dragging = false;

            cx.notify();
            return;
        }

        // 2. Otherwise map seamlessly onto the continuous body layout
        self.edit_target = EditTarget::Body;
        let pos = self.doc_layout.pos_for_point(event.position);
        self.marked_range = None;
        self.pending_format = None;
        self.preferred_x = None;


        if event.click_count >= 3 {
            let text = self
                .document
                .blocks
                .get(pos.block_idx)
                .map(|b| b.cell_text(pos.cell_idx))
                .unwrap_or_default();
            self.sel_anchor = DocPos::cell(pos.block_idx, pos.cell_idx, 0);
            self.sel_head = DocPos::cell(pos.block_idx, pos.cell_idx, text.len());
            self.is_dragging = false;
        } else if event.click_count == 2 {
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
        } else if event.modifiers.shift {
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

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {

        // Law #14 (`Don't tween while held`) + Law #19 (`Rubber band past bounds`):
        // direct 1:1 tracking with hyperbolic rubber-band past `[276, 400]` while dragging the Inspector seam.
        if let InspectorSeamState::Dragging {
            start_x,
            start_width,
        } = self.seam_state
        {
            let raw_w = start_width + (start_x - event.position.x.as_f32());
            let clamped = rubber_clamp(
                raw_w,
                Grid::INSPECTOR_MIN_W,
                Grid::INSPECTOR_MAX_W,
                RUBBER_SEAM_K,
            );
            self.inspector_width = clamped;
            self.inspector_width_anim = Implicit::new(clamped);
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

        let shift = event.keystroke.modifiers.shift;
        let word_mod = event.keystroke.modifiers.control || event.keystroke.modifiers.alt;
        let (start, end) = self.ordered_selection();
        let cur_idx = self.sel_head.block_idx.min(self.document.blocks.len() - 1);
        let cur_cell = self.sel_head.cell_idx;
        let cur_text = self.document.blocks[cur_idx].cell_text(cur_cell);
        let is_code = matches!(self.document.blocks[cur_idx].kind, BlockKind::Code(_));
        let table_dims = match &self.document.blocks[cur_idx].kind {
            BlockKind::Table(tbl) => Some((tbl.rows, tbl.cols)),
            _ => None,
        };

        // Let Cmd/Ctrl single-letter action shortcuts (`Ctrl+B`, `Ctrl+Z`, etc.) dispatch to Actions
        if (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            && !matches!(
                event.keystroke.key.as_str(),
                "left" | "right" | "home" | "end" | "backspace" | "delete"
            )
        {
            return;
        }

        match event.keystroke.key.as_str() {
            "left" => {
                cx.stop_propagation();
                if !shift && start < end {
                    self.set_caret(start, window, cx);
                } else if self.sel_head.offset > 0 {
                    let prev = if word_mod {
                        prev_word_boundary(&cur_text, self.sel_head.offset)
                    } else {
                        prev_char_boundary(&cur_text, self.sel_head.offset)
                    };
                    self.move_cursor_to(
                        DocPos::cell(cur_idx, cur_cell, prev),
                        shift,
                        None,
                        window,
                        cx,
                    );
                } else if table_dims.is_some() && cur_cell > 0 {
                    let prev_c = cur_cell - 1;
                    let prev_len = self.document.blocks[cur_idx].cell_text(prev_c).len();
                    self.move_cursor_to(
                        DocPos::cell(cur_idx, prev_c, prev_len),
                        shift,
                        None,
                        window,
                        cx,
                    );
                } else if cur_idx > 0 {
                    let prev_pos = self.end_pos_of_block(cur_idx - 1);
                    self.move_cursor_to(prev_pos, shift, None, window, cx);
                }
                cx.notify();
            }
            "right" => {
                cx.stop_propagation();
                if !shift && start < end {
                    self.set_caret(end, window, cx);
                } else if self.sel_head.offset < cur_text.len() {
                    let next = if word_mod {
                        next_word_boundary(&cur_text, self.sel_head.offset)
                    } else {
                        next_char_boundary(&cur_text, self.sel_head.offset)
                    };
                    self.move_cursor_to(
                        DocPos::cell(cur_idx, cur_cell, next),
                        shift,
                        None,
                        window,
                        cx,
                    );
                } else if let Some((rows, cols)) = table_dims
                    && cur_cell + 1 < rows * cols
                {
                    self.move_cursor_to(
                        DocPos::cell(cur_idx, cur_cell + 1, 0),
                        shift,
                        None,
                        window,
                        cx,
                    );
                } else if cur_idx + 1 < self.document.blocks.len() {
                    self.move_cursor_to(DocPos::at(cur_idx + 1, 0), shift, None, window, cx);
                }
                cx.notify();
            }
            "home" => {
                cx.stop_propagation();
                let target = if word_mod {
                    DocPos::default()
                } else {
                    self.doc_layout.visual_line_endpoints(self.sel_head).0
                };
                self.move_cursor_to(target, shift, None, window, cx);
                cx.notify();
            }
            "end" => {
                cx.stop_propagation();
                let target = if word_mod {
                    self.end_pos_of_block(self.document.blocks.len() - 1)
                } else {
                    self.doc_layout.visual_line_endpoints(self.sel_head).1
                };
                self.move_cursor_to(target, shift, None, window, cx);
                cx.notify();
            }
            "up" | "down" => {
                cx.stop_propagation();
                let dir = if event.keystroke.key == "up" { -1 } else { 1 };
                let (next_pos, target_x) =
                    self.doc_layout.move_vertical(self.sel_head, dir, self.preferred_x);
                self.move_cursor_to(next_pos, shift, Some(target_x), window, cx);
                cx.notify();
            }
            "enter" => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                if let Some((rows, cols)) = table_dims {
                    let r = cur_cell / cols;
                    if r + 1 < rows {
                        self.set_caret(DocPos::cell(cur_idx, cur_cell + cols, 0), window, cx);
                    } else {
                        let block_id = self.document.blocks[cur_idx].id;
                        if self.document.insert_next_block_after(block_id).is_ok() {
                            self.set_caret(DocPos::at(cur_idx + 1, 0), window, cx);
                            self.mark_dirty(cx);
                        }
                    }
                    cx.notify();
                    return;
                }

                let pos = if start < end {
                    self.document.delete_doc_range(start, end)
                } else {
                    start
                };
                let block_id = self.document.blocks[pos.block_idx].id;
                if shift || is_code {
                    if let Ok(caret) =
                        self.document
                            .replace_range(block_id, pos.offset..pos.offset, "\n")
                    {
                        self.set_caret(DocPos::at(pos.block_idx, caret), window, cx);
                        self.mark_dirty(cx);
                    }
                } else if let Ok(result_id) = self.document.split_block_at(block_id, pos.offset) {
                    if result_id == block_id {
                        // Exited empty bullet/list item in-place!
                        self.set_caret(DocPos::at(pos.block_idx, 0), window, cx);
                    } else {
                        self.set_caret(DocPos::at(pos.block_idx + 1, 0), window, cx);
                    }
                    self.mark_dirty(cx);
                }
            }
            "backspace" => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                if start < end {
                    let caret = self.document.delete_doc_range(start, end);
                    self.set_caret(caret, window, cx);
                    self.mark_dirty(cx);
                } else if table_dims.is_some() {
                    if start.offset > 0 {
                        let prev = if word_mod {
                            prev_word_boundary(&cur_text, start.offset)
                        } else {
                            prev_char_boundary(&cur_text, start.offset)
                        };
                        let id = self.document.blocks[start.block_idx].id;
                        if let Ok(c) = self.document.replace_table_cell_range(
                            id,
                            cur_cell,
                            prev..start.offset,
                            "",
                        ) {
                            self.set_caret(DocPos::cell(start.block_idx, cur_cell, c), window, cx);
                            self.mark_dirty(cx);
                        }
                    } else if cur_cell == 0
                        && self.document.blocks[start.block_idx]
                            .plain_text()
                            .trim()
                            .is_empty()
                        && self.document.blocks.len() > 1
                    {
                        self.document.blocks.remove(start.block_idx);
                        let target_idx = start.block_idx.saturating_sub(1);
                        let pos = self.end_pos_of_block(target_idx);
                        self.set_caret(pos, window, cx);
                        self.mark_dirty(cx);
                    }
                } else if matches!(
                    self.document.blocks[start.block_idx].kind,
                    BlockKind::Image(_) | BlockKind::Divider
                ) && self.document.blocks.len() > 1
                {
                    self.document.blocks.remove(start.block_idx);
                    let target_idx = start.block_idx.saturating_sub(1);
                    let pos = self.end_pos_of_block(target_idx);
                    self.set_caret(pos, window, cx);
                    self.mark_dirty(cx);
                } else if start.offset > 0 {
                    let prev = if word_mod {
                        prev_word_boundary(&cur_text, start.offset)
                    } else {
                        prev_char_boundary(&cur_text, start.offset)
                    };
                    let block_id = self.document.blocks[start.block_idx].id;
                    if let Ok(caret) = self.document.replace_range(block_id, prev..start.offset, "")
                    {
                        self.set_caret(DocPos::at(start.block_idx, caret), window, cx);
                        self.mark_dirty(cx);
                    }
                } else {
                    let block_id = self.document.blocks[start.block_idx].id;
                    if let Ok(Some((res_id, join_off))) =
                        self.document.merge_with_previous(block_id)
                        && let Some(new_idx) =
                            self.document.blocks.iter().position(|b| b.id == res_id)
                    {
                        self.set_caret(DocPos::at(new_idx, join_off), window, cx);
                        self.mark_dirty(cx);
                    }
                }
            }
            "delete" => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                if start < end {
                    let caret = self.document.delete_doc_range(start, end);
                    self.set_caret(caret, window, cx);
                    self.mark_dirty(cx);
                } else if table_dims.is_some() {
                    if start.offset < cur_text.len() {
                        let next = if word_mod {
                            next_word_boundary(&cur_text, start.offset)
                        } else {
                            next_char_boundary(&cur_text, start.offset)
                        };
                        let id = self.document.blocks[start.block_idx].id;
                        if let Ok(c) = self.document.replace_table_cell_range(
                            id,
                            cur_cell,
                            start.offset..next,
                            "",
                        ) {
                            self.set_caret(DocPos::cell(start.block_idx, cur_cell, c), window, cx);
                            self.mark_dirty(cx);
                        }
                    }
                } else if start.offset < cur_text.len() {
                    let next = if word_mod {
                        next_word_boundary(&cur_text, start.offset)
                    } else {
                        next_char_boundary(&cur_text, start.offset)
                    };
                    let block_id = self.document.blocks[start.block_idx].id;
                    if let Ok(caret) =
                        self.document.replace_range(block_id, start.offset..next, "")
                    {
                        self.set_caret(DocPos::at(start.block_idx, caret), window, cx);
                        self.mark_dirty(cx);
                    }
                } else if start.block_idx + 1 < self.document.blocks.len() {
                    let next_id = self.document.blocks[start.block_idx + 1].id;
                    if let Ok(Some((_, join_off))) = self.document.merge_with_previous(next_id) {
                        self.set_caret(DocPos::at(start.block_idx, join_off), window, cx);
                        self.mark_dirty(cx);
                    }
                }
            }
            "tab" => {
                cx.stop_propagation();
                if let Some((rows, cols)) = table_dims {
                    let total = rows * cols;
                    if shift {
                        if cur_cell > 0 {
                            let prev_c = cur_cell - 1;
                            let len = self.document.blocks[cur_idx].cell_text(prev_c).len();
                            self.set_caret(DocPos::cell(cur_idx, prev_c, len), window, cx);
                        }
                    } else if cur_cell + 1 < total {
                        let next_c = cur_cell + 1;
                        let len = self.document.blocks[cur_idx].cell_text(next_c).len();
                        self.set_caret(DocPos::cell(cur_idx, next_c, len), window, cx);
                    } else {
                        // Tab on the final cell appends a new row cleanly!
                        self.mutate_active_table(cx, |t| t.add_row());
                        self.set_caret(DocPos::cell(cur_idx, total, 0), window, cx);
                    }
                    cx.notify();
                    return;
                }

                let in_list = self.document.effective_list_kind(cur_idx) != ListKind::None;
                if shift || (in_list && start.offset == 0) {
                    self.adjust_paragraph_indent(if shift { -1 } else { 1 }, window, cx);
                    return;
                }

                self.history.record(self.document.clone());
                let pos = if start < end {
                    self.document.delete_doc_range(start, end)
                } else {
                    start
                };
                let block_id = self.document.blocks[pos.block_idx].id;
                if let Ok(caret) =
                    self.document
                        .replace_range(block_id, pos.offset..pos.offset, "    ")
                {
                    self.set_caret(DocPos::at(pos.block_idx, caret), window, cx);
                    self.mark_dirty(cx);
                }
            }
            _ => {}
        }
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
                let next_slot = slot.next_in_band();
                self.edit_target = EditTarget::Band {
                    page_idx,
                    slot: next_slot,
                };
                self.band_caret = self.band_text(next_slot).len();
                cx.notify();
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
            "backspace" => {
                cx.stop_propagation();
                if self.band_caret > 0 {
                    self.history.record(self.document.clone());
                    let cur = self.band_caret;
                    let text = self.band_text_mut(slot);
                    let prev = prev_char_boundary(text, cur);
                    text.replace_range(prev..cur, "");
                    self.band_caret = prev;
                    self.mark_dirty(cx);
                }
            }
            "delete" => {
                cx.stop_propagation();
                if self.band_caret < len {
                    self.history.record(self.document.clone());
                    let cur = self.band_caret;
                    let text = self.band_text_mut(slot);
                    let next = next_char_boundary(text, cur);
                    text.replace_range(cur..next, "");
                    self.mark_dirty(cx);
                }
            }
            "down" | "up" => {
                cx.stop_propagation();
                self.edit_target = EditTarget::Body;
                let _ = window;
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
                self.end_pos_of_block(self.document.blocks.len() - 1)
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

    fn end_pos_of_block(&self, idx: usize) -> DocPos {
        match &self.document.blocks[idx].kind {
            BlockKind::Table(tbl) => {
                let last_c = tbl.cell_count().saturating_sub(1);
                DocPos::cell(idx, last_c, tbl.cell_text(last_c).len())
            }
            _ => DocPos::at(idx, self.document.blocks[idx].plain_text().len()),
        }
    }

    // ── Formatting & Style Operations ──────────────────────────────────────────

    pub(crate) fn toggle_format_on_active(
        &mut self,
        flag: FormatFlag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            self.history.record(self.document.clone());
            self.document.toggle_format_doc_range(start, end, flag);
            self.pending_format = None;
            window.focus(&self.doc_focus, cx);
            self.sync_inspector_widgets(window, cx);
            self.mark_dirty(cx);
        } else {
            // Collapsed cursor: toggle pending typing format WITHOUT mutating the whole paragraph!
            let mut fmt = self.effective_typing_format();
            fmt.toggle(flag);
            self.pending_format = Some(fmt);
            window.focus(&self.doc_focus, cx);
            self.sync_inspector_widgets(window, cx);
            cx.notify();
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
            self.history.record(self.document.clone());
            self.document.mutate_format_doc_range(start, end, |fmt| {
                fmt.font_family = Some(family_key.clone());
            });
            window.focus(&self.doc_focus, cx);
            self.mark_dirty(cx);
        } else {
            let id = self.selected_style.clone();
            self.mutate_style(&id, window, cx, |def| def.font_family = family_key);
        }
    }

    fn apply_font_face_choice(
        &mut self,
        weight: FontWeight,
        italic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            self.history.record(self.document.clone());
            self.document.mutate_format_doc_range(start, end, |fmt| {
                fmt.bold = matches!(weight, FontWeight::Bold | FontWeight::SemiBold);
                fmt.italic = italic;
            });
            window.focus(&self.doc_focus, cx);
            self.mark_dirty(cx);
        } else {
            let id = self.selected_style.clone();
            self.mutate_style(&id, window, cx, |def| {
                def.font_weight = weight;
                def.italic = italic;
            });
        }
    }

    fn apply_character_style(
        &mut self,
        cs: CharacterStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            self.history.record(self.document.clone());
            self.document.mutate_format_doc_range(start, end, |fmt| {
                fmt.char_style = cs;
            });
            window.focus(&self.doc_focus, cx);
            self.mark_dirty(cx);
        } else {
            let mut fmt = self.effective_typing_format();
            fmt.char_style = cs;
            self.pending_format = Some(fmt);
            window.focus(&self.doc_focus, cx);
            cx.notify();
        }
    }

    fn apply_text_color(
        &mut self,
        hex: u32,
        record_history: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            if record_history {
                self.history.record(self.document.clone());
            }
            self.document.mutate_format_doc_range(start, end, |fmt| {
                fmt.text_rgb = Some(hex);
            });
            window.focus(&self.doc_focus, cx);
            self.mark_dirty(cx);
        } else {
            let mut fmt = self.effective_typing_format();
            fmt.text_rgb = Some(hex);
            self.pending_format = Some(fmt);
            cx.notify();
        }
    }

    pub(crate) fn clear_character_overrides(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        if start < end {
            self.history.record(self.document.clone());
            self.document.mutate_format_doc_range(start, end, |fmt| {
                *fmt = TextFormat::default();
            });
            self.sync_inspector_widgets(window, cx);
            self.mark_dirty(cx);
        } else {
            self.pending_format = Some(TextFormat::default());
            self.sync_inspector_widgets(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn redefine_style_from_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fmt = self.effective_typing_format();
        let id = self.selected_style.clone();
        self.mutate_style(&id, window, cx, |def| {
            if let Some(f) = fmt.font_family {
                def.font_family = f;
            }
            if let Some(c) = fmt.text_rgb {
                def.text_rgb = c;
            }
            if fmt.bold {
                def.font_weight = FontWeight::Bold;
            }
            if fmt.italic {
                def.italic = true;
            }
        });
        self.status_note = Some("Updated style from selection".to_string());
    }

    pub(crate) fn apply_paragraph_align(
        &mut self,
        align: TextAlign,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.blocks.is_empty() {
            return;
        }
        self.history.record(self.document.clone());
        let (start, end) = self.ordered_selection();
        let max_idx = self.document.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);
        for block in &mut self.document.blocks[s_idx..=e_idx] {
            match &mut block.kind {
                BlockKind::Paragraph { align_override, .. } => *align_override = Some(align),
                BlockKind::Image(img) => img.align = align,
                _ => {}
            }
        }
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    pub(crate) fn adjust_paragraph_indent(
        &mut self,
        delta: i8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.blocks.is_empty() {
            return;
        }
        self.history.record(self.document.clone());
        let (start, end) = self.ordered_selection();
        let max_idx = self.document.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);
        for block in &mut self.document.blocks[s_idx..=e_idx] {
            if let BlockKind::Paragraph { indent_level, .. } = &mut block.kind {
                let next = (i16::from(*indent_level) + i16::from(delta)).clamp(0, 6) as u8;
                *indent_level = next;
            }
        }
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    pub fn apply_list_kind(
        &mut self,
        kind: ListKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.blocks.is_empty() {
            return;
        }
        self.history.record(self.document.clone());
        let (start, end) = self.ordered_selection();
        let max_idx = self.document.blocks.len() - 1;
        let s_idx = start.block_idx.min(max_idx);
        let e_idx = end.block_idx.min(max_idx);
        for block in &mut self.document.blocks[s_idx..=e_idx] {
            if let BlockKind::Paragraph { list_override, .. } = &mut block.kind {
                *list_override = Some(kind);
            }
        }
        window.focus(&self.doc_focus, cx);
        self.sync_inspector_widgets(window, cx);
        self.mark_dirty(cx);
    }

    pub(crate) fn select_and_apply_style(
        &mut self,
        id: StyleId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_style = id.clone();
        let (start, end) = self.ordered_selection();
        if !self.document.blocks.is_empty() {
            self.history.record(self.document.clone());
            let max_idx = self.document.blocks.len() - 1;
            for idx in start.block_idx.min(max_idx)..=end.block_idx.min(max_idx) {
                let block_id = self.document.blocks[idx].id;
                let _ = self.document.set_block_style(block_id, id.clone());
            }
            window.focus(&self.doc_focus, cx);
            self.sync_inspector_widgets(window, cx);
            self.mark_dirty(cx);
        } else {
            self.sync_inspector_widgets(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn mutate_style(
        &mut self,
        id: &StyleId,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut StyleDef),
    ) {
        self.history.record(self.document.clone());
        if let Some(def) = self.document.styles.get_mut(id) {
            f(def);
            self.sync_inspector_widgets(window, cx);
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn create_custom_style_from_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base = self.selected_style.clone();
        let next_num = self.document.styles.iter().filter(|s| !s.built_in).count() + 1;
        let name = format!("Custom Style {next_num}");
        if let Ok(new_id) = self.document.styles.create_custom(name, &base) {
            self.select_and_apply_style(new_id, window, cx);
            self.status_note = Some("Created custom style".to_string());
        }
    }

    pub(crate) fn delete_selected_custom_style(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.selected_style.clone();
        if self.document.styles.remove(&target).is_ok() {
            for block in &mut self.document.blocks {
                if block.style == target {
                    block.style = StyleId::new("body");
                }
            }
            self.selected_style = StyleId::new("body");
            self.sync_inspector_widgets(window, cx);
            self.status_note = Some("Deleted custom style".to_string());
            self.mark_dirty(cx);
        }
    }

    // ── Insertions & Rich Blocks ──────────────────────────────────────────────

    fn insert_paragraph_here(&mut self, style_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        let style = if self.document.styles.get(&StyleId::new(style_id)).is_some() {
            StyleId::new(style_id)
        } else {
            StyleId::new("body")
        };
        let cur = self.sel_head.block_idx;
        let _ = self.document.insert_block_after(
            cur,
            style,
            BlockKind::Paragraph {
                runs: vec![everyword_core::InlineRun::plain("")],
                list_override: None,
                indent_level: 0,
                align_override: None,
                page_break_before: false,
            },
        );
        let next_idx = if self.document.blocks.len() == 1 {
            0
        } else {
            (cur + 1).min(self.document.blocks.len() - 1)
        };
        self.set_caret(DocPos::at(next_idx, 0), window, cx);
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    fn insert_page_break(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        let cur = self.sel_head.block_idx;
        let _ = self.document.insert_block_after(
            cur,
            StyleId::new("body"),
            BlockKind::Paragraph {
                runs: vec![everyword_core::InlineRun::plain("")],
                list_override: None,
                indent_level: 0,
                align_override: None,
                page_break_before: true,
            },
        );
        let next_idx = (cur + 1).min(self.document.blocks.len() - 1);
        self.set_caret(DocPos::at(next_idx, 0), window, cx);
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    fn insert_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        let cur = self.sel_head.block_idx;
        let _ = self.document.insert_table_after(cur, 4, 4, true);
        let tbl_idx = (cur + 1).min(self.document.blocks.len() - 1);
        self.set_caret(DocPos::cell(tbl_idx, 4, 0), window, cx);
        self.format_tab = FormatTab::Layout;
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    fn insert_code_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        let cur = self.sel_head.block_idx;
        let sample = "fn step(s1: bool, s0: bool) -> u8 {\n    (u8::from(s1) << 1) | u8::from(s0)\n}";
        let _ = self.document.insert_block_after(
            cur,
            StyleId::new("code"),
            BlockKind::Code(CodeBlock {
                language: "rust".to_string(),
                source: sample.to_string(),
                show_line_numbers: true,
            }),
        );
        let code_idx = (cur + 1).min(self.document.blocks.len() - 1);
        self.set_caret(DocPos::at(code_idx, sample.len()), window, cx);
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    fn insert_divider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        let cur = self.sel_head.block_idx;
        let _ = self.document.insert_divider_after(cur);
        let div_idx = (cur + 1).min(self.document.blocks.len() - 1);
        self.set_caret(DocPos::at(div_idx, 0), window, cx);
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    fn insert_callout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        if self.document.styles.get(&StyleId::new("callout")).is_none() {
            let mut def = self.fallback_body_style();
            def.id = StyleId::new("callout");
            def.name = "Callout".to_string();
            def.built_in = false;
            def.text_rgb = 0x3b0764;
            def.decoration.background_rgb = Some(0xf5f3ff);
            def.decoration.left_accent_rgb = Some(ChromeColors::PURPLE_ACTIVE);
            def.decoration.left_accent_pt = 3.0;
            def.decoration.padding_pt = 8.0;
            def.next_style = Some(StyleId::new("body"));
            self.document.styles.upsert(def);
        }
        self.insert_paragraph_here("callout", window, cx);
    }

    pub(crate) fn mutate_active_table(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TableBlock),
    ) {
        let before = self.document.clone();
        if let Some(block) = self.document.blocks.get_mut(self.sel_head.block_idx)
            && let BlockKind::Table(tbl) = &mut block.kind
        {
            self.history.record(before);
            f(tbl);
            let max_c = tbl.cell_count().saturating_sub(1);
            self.sel_head.cell_idx = self.sel_head.cell_idx.min(max_c);
            self.sel_anchor = self.sel_head;
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn mutate_active_code(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut CodeBlock),
    ) {
        let before = self.document.clone();
        if let Some(block) = self.document.blocks.get_mut(self.sel_head.block_idx)
            && let BlockKind::Code(code) = &mut block.kind
        {
            self.history.record(before);
            f(code);
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn scale_active_image(&mut self, factor: f32, cx: &mut Context<Self>) {
        let budget = everyword_core::SpaceBudget {
            available_width_pt: self.document.page_setup.content_width_pt(),
            remaining_height_pt: self.document.page_setup.content_height_pt(),
        };
        let before = self.document.clone();
        if let Some(block) = self.document.blocks.get_mut(self.sel_head.block_idx)
            && let BlockKind::Image(img) = &mut block.kind
        {
            let next_w = (img.display_width_pt * factor).clamp(60.0, budget.available_width_pt);
            let next_h = (next_w / img.intrinsic.aspect_ratio()).max(40.0);
            if matches!(
                check_image_fit(img.intrinsic, next_w, next_h, budget),
                FitOutcome::Fits { .. }
            ) {
                self.history.record(before);
                img.display_width_pt = next_w.round();
                img.display_height_pt = next_h.round();
                self.mark_dirty(cx);
            }
        }
    }

    pub fn dispatch_image_staging(
        &mut self,
        event: ImageStagingEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.image_staging = transition_image_staging(self.image_staging.clone(), event);
        if let ImageStagingState::Staging {
            width_pt,
            height_pt,
            ..
        } = self.image_staging
        {
            self.stage_width_spin
                .update(cx, |s, cx| s.set_value(f64::from(width_pt), window, cx));
            self.stage_height_spin
                .update(cx, |s, cx| s.set_value(f64::from(height_pt), window, cx));
        }
        cx.notify();
    }

    pub(crate) fn commit_staged_image_with_flight(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flight_seed = match self.image_staging {
            ImageStagingState::Staging {
                visual,
                width_pt,
                height_pt,
                fit: FitOutcome::Fits { .. },
                ..
            } if !cx.reduce_motion() => {
                let vw = window.viewport_size().width.as_f32().max(640.0);
                let preview_w = 272.0_f32;
                let preview_h = (preview_w * (height_pt / width_pt.max(1.0))).clamp(84.0, 176.0);
                let origin_x = (vw - 336.0) * 0.5 + 32.0;
                let origin_y = 68.0 + 44.0;
                Some((
                    visual,
                    Bounds::new(
                        point(px(origin_x), px(origin_y)),
                        size(px(preview_w), px(preview_h)),
                    ),
                ))
            }
            _ => None,
        };

        self.commit_staged_image(window, cx);

        if let Some((visual, from_bounds)) = flight_seed {
            self.figure_flight = Some(FigureFlight {
                block_idx: self.sel_head.block_idx,
                visual,
                from_bounds,
                progress: Implicit::new(0.0),
            });
        }
    }

    pub fn commit_staged_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ImageStagingState::Staging {
            visual,
            ref caption,
            intrinsic,
            width_pt,
            height_pt,
            align,
            fit: FitOutcome::Fits { .. },
            ..
        } = self.image_staging
        else {
            return;
        };
        let caption_str = caption.clone();
        self.history.record(self.document.clone());
        let cur = self.sel_head.block_idx;
        let _ = self.document.insert_image_after(
            cur,
            ImageBlock {
                asset_id: format!("fig-{visual:?}").to_lowercase(),
                alt_text: caption_str,
                intrinsic,
                display_width_pt: width_pt,
                display_height_pt: height_pt,
                visual,
                align,
            },
        );
        self.image_staging =
            transition_image_staging(self.image_staging.clone(), ImageStagingEvent::Commit);
        let img_idx = (cur + 1).min(self.document.blocks.len() - 1);
        self.set_caret(DocPos::at(img_idx, 0), window, cx);
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    // ── Clipboard, Undo/Redo, Vault Persistence ───────────────────────────────

    fn copy_selection(&self, cx: &mut Context<Self>) {
        let (start, end) = self.ordered_selection();
        if start == end {
            return;
        }
        let text = self.document.extract_doc_range(start, end);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (start, end) = self.ordered_selection();
        if start == end {
            return;
        }
        self.copy_selection(cx);
        self.history.record(self.document.clone());
        let caret = self.document.delete_doc_range(start, end);
        self.set_caret(caret, window, cx);
        self.mark_dirty(cx);
    }

    fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if self.document.blocks.is_empty() {
            return;
        }
        self.history.record(self.document.clone());
        let (start, end) = self.ordered_selection();
        let mut pos = if start < end {
            self.document.delete_doc_range(start, end)
        } else {
            start
        };

        if matches!(self.document.blocks[pos.block_idx].kind, BlockKind::Table(_)) {
            let id = self.document.blocks[pos.block_idx].id;
            let flat = pasted.replace(['\r', '\n'], " ");
            if let Ok(c) = self.document.replace_table_cell_range(
                id,
                pos.cell_idx,
                pos.offset..pos.offset,
                &flat,
            ) {
                self.set_caret(DocPos::cell(pos.block_idx, pos.cell_idx, c), window, cx);
                self.mark_dirty(cx);
            }
            return;
        }

        let normalized = pasted.replace("\r\n", "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                let block_id = self.document.blocks[pos.block_idx].id;
                if self.document.split_block_at(block_id, pos.offset).is_ok() {
                    pos = DocPos::at(pos.block_idx + 1, 0);
                }
            }
            let block_id = self.document.blocks[pos.block_idx].id;
            if let Ok(caret) = self
                .document
                .replace_range(block_id, pos.offset..pos.offset, line)
            {
                pos.offset = caret;
            }
        }
        self.set_caret(pos, window, cx);
        self.mark_dirty(cx);
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.history.undo(self.document.clone()) {
            self.document = prev;
            window.set_window_title(&self.document.title);
            self.clamp_selection(window, cx);
            self.mark_dirty(cx);
        }
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.history.redo(self.document.clone()) {
            self.document = next;
            window.set_window_title(&self.document.title);
            self.clamp_selection(window, cx);
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::Edited);
        let timer = cx.background_executor().timer(Duration::from_millis(600));
        self.autosave = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let Ok(Some((revision, snapshot, vault))) = this.update(cx, |this, cx| {
                let SaveState::Dirty { revision } = this.save_state else { return None };
                this.save_state = SaveState::Saving { revision };
                cx.notify();
                Some((revision, this.document.clone(), this.vault.clone()))
            }) else { return };
            let prepared = cx.background_spawn(async move {
                vault.ok_or_else(|| "Local vault unavailable".to_string())?
                    .prepare_document(&snapshot).map_err(|e| e.to_string())
            }).await;
            let _ = this.update(cx, |this, cx| {
                if this.save_state == (SaveState::Saving { revision }) {
                    let result = prepared.and_then(|p| p.commit().map_err(|e| e.to_string()));
                    this.save_state = transition_save_state(this.save_state.clone(), match result {
                        Ok(_) => SaveEvent::FlushSucceeded { flushed_revision: revision },
                        Err(reason) => SaveEvent::FlushFailed { reason },
                    });
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn save_style_set_to_vault(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            self.status_note = Some("Local vault unavailable".to_string());
            cx.notify();
            return;
        };
        let slug = self
            .document
            .styles
            .name
            .to_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        match vault.save_style_set(&slug, &self.document.styles) {
            Ok(_) => {
                self.saved_style_sets = vault.list_style_sets().unwrap_or_default();
                self.status_note = Some(format!("Saved style set '{slug}'"));
            }
            Err(err) => {
                self.status_note = Some(format!("Vault error: {err}"));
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
        if let Ok(set) = vault.load_style_set(slug) {
            self.history.record(self.document.clone());
            self.document.styles = set;
            self.sync_inspector_widgets(window, cx);
            self.status_note = Some(format!("Applied vault set '{slug}'"));
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn load_template(
        &mut self,
        template: TemplateKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history.record(self.document.clone());
        let mut replacement = Document::from_template(template);
        replacement.id.clone_from(&self.document.id);
        self.document = replacement;
        window.set_window_title(&self.document.title);
        let title = self.document.title.clone();
        self.title_field
            .update(cx, |tf, cx| tf.set_text(&title, window, cx));
        self.set_caret(DocPos::default(), window, cx);
        self.status_note = Some(format!("Loaded {} template", template.label()));
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

    fn flush_save(&mut self, cx: &mut Context<Self>) {
        self.autosave = None;
        let rev = match self.save_state {
            SaveState::Saved { revision }
            | SaveState::Dirty { revision }
            | SaveState::Saving { revision }
            | SaveState::Failed { revision, .. } => revision,
        };
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::FlushStarted);
        let outcome = match &self.vault {
            Some(vault) => vault
                .save_document(&self.document)
                .map(|_| ())
                .map_err(|err| err.to_string()),
            None => Err("Local vault unavailable".to_owned()),
        };
        self.save_state = match outcome {
            Ok(()) => {
                if !cx.reduce_motion() {
                    self.save_feedback = SaveFeedback::Confirming {
                        ring: Implicit::new(0.0),
                    };
                }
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
        cx.notify();
    }

    fn can_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(self.save_state, SaveState::Saved { .. }) {
            self.flush_save(cx);
        }
        if let SaveState::Failed { reason, .. } = &self.save_state {
            menus::show_error("Couldn’t save before closing", format!("{reason}. Use File → Export Document to save a copy."), window, cx);
            return false;
        }
        true
    }

    fn save_status_meta(&self) -> (u32, &'static str) {
        match self.save_state {
            SaveState::Saved { .. } => (ChromeColors::MINT, "Saved"),
            SaveState::Dirty { .. } => (ChromeColors::AMBER, "Edited"),
            SaveState::Saving { .. } => (ChromeColors::PURPLE, "Saving"),
            SaveState::Failed { .. } => (ChromeColors::CORAL, "Save failed"),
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
        if let EditTarget::Band { slot, .. } = self.edit_target {
            self.history.record(self.document.clone());
            let cur = self.band_caret;
            let text = self.band_text_mut(slot);
            let r = range_utf16
                .map(|u| utf16_range_to_utf8(text, u))
                .unwrap_or_else(|| {
                    let c = text.floor_char_boundary(cur.min(text.len()));
                    c..c
                });
            text.replace_range(r.clone(), new_text);
            self.band_caret = r.start + new_text.len();
            self.mark_dirty(cx);
            return;
        }

        if self.document.blocks.is_empty() {
            return;
        }
        let typing_fmt = self.pending_format.clone();
        let (start, end) = self.ordered_selection();
        self.history.record(self.document.clone());
        let pos = if range_utf16.is_none() && start < end {
            self.document.delete_doc_range(start, end)
        } else {
            self.sel_head
        };

        let block_id = self.document.blocks[pos.block_idx].id;
        if matches!(self.document.blocks[pos.block_idx].kind, BlockKind::Table(_)) {
            let text = self.document.blocks[pos.block_idx].cell_text(pos.cell_idx);
            let range = range_utf16
                .map(|r| utf16_range_to_utf8(&text, r))
                .unwrap_or(pos.offset..pos.offset);
            if let Ok(caret) =
                self.document
                    .replace_table_cell_range(block_id, pos.cell_idx, range, new_text)
            {
                self.set_caret(DocPos::cell(pos.block_idx, pos.cell_idx, caret), window, cx);
                self.mark_dirty(cx);
            }
            return;
        }

        let text = self.document.blocks[pos.block_idx].plain_text();
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&text, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or(pos.offset..pos.offset);
        self.marked_range = None;

        if let Ok(caret) = self.document.replace_range_with_format(
            block_id,
            range,
            new_text,
            typing_fmt.clone(),
        ) {
            self.sel_anchor = DocPos::at(pos.block_idx, caret);
            self.sel_head = self.sel_anchor;
            self.preferred_x = None;
            // Keep pending_format active while continuing to type at this caret!
            self.pending_format = typing_fmt;
            self.sync_selected_style_and_widgets(window, cx);
            self.mark_dirty(cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.blocks.is_empty() || matches!(self.edit_target, EditTarget::Band { .. }) {
            return;
        }
        let typing_fmt = self.pending_format.clone();
        let (start, end) = self.ordered_selection();
        let pos = if range_utf16.is_none() && start < end {
            self.document.delete_doc_range(start, end)
        } else {
            self.sel_head
        };
        let block_id = self.document.blocks[pos.block_idx].id;
        let text = self.document.blocks[pos.block_idx].plain_text();
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&text, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or(pos.offset..pos.offset);
        let r_start = range.start;
        if let Ok(r_end) =
            self.document
                .replace_range_with_format(block_id, range, new_text, typing_fmt)
        {
            self.marked_range = (!new_text.is_empty()).then_some(r_start..r_end);
            if let Some(sel_u16) = new_selected_range_utf16 {
                let updated = self.document.blocks[pos.block_idx].plain_text();
                let rel = utf16_range_to_utf8(new_text, sel_u16);
                self.sel_anchor = DocPos::at(pos.block_idx, (r_start + rel.start).min(updated.len()));
                self.sel_head = DocPos::at(pos.block_idx, (r_start + rel.end).min(updated.len()));
            } else {
                self.set_caret(DocPos::at(pos.block_idx, r_end), window, cx);
            }
            self.mark_dirty(cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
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
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let pos = self.doc_layout.pos_for_point(point);
        let text = self.document.blocks.get(pos.block_idx)?.cell_text(pos.cell_idx);
        Some(utf8_offset_to_utf16(&text, pos.offset))
    }
}

struct InspectorContent {
    owner: parallax::gpui::WeakEntity<EditorShell>,
    scroll: ScrollHandle,
    width: f32,
}

impl Render for InspectorContent {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        let Ok(theme) = Theme::try_global(cx) else {
            return div().into_any_element();
        };
        let body = inspector::render_inspector_sidebar(
            owner.read(cx).inspector_mode,
            owner.clone(),
            (self.width - Grid::INSPECTOR_PAD * 2.).max(240.),
            theme.colors.border, theme.colors.muted_foreground, theme.colors.foreground,
        );
        ScrollView::new("inspector-scroll")
            .size_full()
            .track_scroll(&self.scroll)
            .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
            .accessibility_label("Format and Document Inspector")
            .child(div().p(px(Grid::INSPECTOR_PAD)).child(body))
            .into_any_element()
    }
}

#[derive(Clone, PartialEq)]
struct ToolbarState {
    title: String,
    editing_title: bool,
    mode: Option<InspectorMode>,
    staging_open: bool,
    can_undo: bool,
    can_redo: bool,
    status: (u32, &'static str),
    pulse: Option<f32>,
    fg: Hsla,
}

struct Toolbar {
    owner: Entity<EditorShell>,
    state: ToolbarState,
}

impl Render for Toolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner.update(cx, |shell, cx| shell.render_toolbar(&self.state, window, cx))
    }
}

impl EditorShell {
    fn render_toolbar(
        &self,
        state: &ToolbarState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> parallax::gpui::AnyElement {
        let (status_hex, status_label) = state.status;
        let fg = state.fg;
        let dim_fg: Hsla = rgb(ChromeColors::DIM_FG).into();
        let purple_soft: Hsla = rgb(ChromeColors::PURPLE_SOFT).into();
        let view_ins_grp = cx.entity().clone();
        let view_obj_grp = cx.entity().clone();
        let view_hist_grp = cx.entity().clone();
        let view_mode_grp = cx.entity().clone();
        let selected_mode_idx = state.mode.map(|mode| match mode {
            InspectorMode::Format => 0,
            InspectorMode::Document => 1,
        });
        // Build toolbar segments using concentric borderless `action_strip` + `sliding_rail`
        let add_strip = inspector::action_strip(
            "tb-add-capsule",
            [false, false],
            ["Insert Paragraph", "Insert Page Break"],
            [
                vector_icon(IconGlyph::Plus, 15., fg).into_any_element(),
                vector_icon(IconGlyph::SectionAdd, 15., fg).into_any_element(),
            ],
            window,
            cx,
            move |idx, window, cx| {
                view_ins_grp.update(cx, |s, cx| {
                    if idx == 0 {
                        s.insert_paragraph_here("body", window, cx);
                    } else {
                        s.insert_page_break(window, cx);
                    }
                });
            },
        );

        let object_strip = inspector::action_strip(
            "tb-object-capsule",
            [false, false, false, false, false, false],
            [
                "Page Break",
                "Insert Table",
                "Insert Quote",
                "Insert Heading",
                "Insert Code Block",
                "Insert Horizontal Rule",
            ],
            [
                vector_icon(IconGlyph::PageBreak, 15., fg).into_any_element(),
                vector_icon(IconGlyph::Table, 15., fg).into_any_element(),
                vector_icon(IconGlyph::Quote, 15., fg).into_any_element(),
                vector_icon(IconGlyph::Heading, 15., fg).into_any_element(),
                vector_icon(IconGlyph::Code, 15., fg).into_any_element(),
                vector_icon(IconGlyph::Divider, 15., fg).into_any_element(),
            ],
            window,
            cx,
            move |idx, window, cx| {
                view_obj_grp.update(cx, |s, cx| match idx {
                    0 => s.insert_page_break(window, cx),
                    1 => s.insert_table(window, cx),
                    2 => s.insert_paragraph_here("quote", window, cx),
                    3 => s.insert_paragraph_here("heading-2", window, cx),
                    4 => s.insert_code_block(window, cx),
                    _ => s.insert_divider(window, cx),
                });
            },
        );

        let can_undo = state.can_undo;
        let can_redo = state.can_redo;
        let undo_tint = if can_undo { fg } else { dim_fg };
        let redo_tint = if can_redo { fg } else { dim_fg };
        let history_strip = inspector::action_strip(
            "tb-history-strip",
            [false, false],
            ["Undo", "Redo"],
            [
                vector_icon(IconGlyph::Undo, 15., undo_tint).into_any_element(),
                vector_icon(IconGlyph::Redo, 15., redo_tint).into_any_element(),
            ],
            window,
            cx,
            move |idx, window, cx| {
                view_hist_grp.update(cx, |s, cx| {
                    if idx == 0 {
                        s.undo(window, cx);
                    } else {
                        s.redo(window, cx);
                    }
                });
            },
        );

        let mode_rail = inspector::sliding_rail(
            "tb-inspector-mode",
            selected_mode_idx,
            68.0,
            ["Format Inspector", "Document Setup"],
            [
                vector_icon(IconGlyph::Brush, 15., fg).into_any_element(),
                vector_icon(IconGlyph::DocumentPage, 15., fg).into_any_element(),
            ],
            window,
            cx,
            move |idx, _, cx| {
                view_mode_grp.update(cx, |s, cx| {
                    let target = if idx == 0 {
                        InspectorMode::Format
                    } else {
                        InspectorMode::Document
                    };
                    if s.inspector_open && s.inspector_mode == target {
                        s.inspector_open = false;
                    } else {
                        s.inspector_open = true;
                        s.inspector_mode = target;
                    }
                    cx.notify();
                });
            },
        );

        let media_icon = crossfade_icon(
            "tb-media-icon-swap",
            state.staging_open,
            (IconGlyph::Image, purple_soft),
            (IconGlyph::Close, rgb(0xffffff).into()),
            15.0,
            window,
            cx,
        );
        let save_icon = crossfade_icon(
            "tb-save-icon-swap",
            state.pulse.is_some(),
            (IconGlyph::SaveArrow, fg),
            (IconGlyph::Check, rgb(ChromeColors::MINT).into()),
            15.0,
            window,
            cx,
        );

        let close_window = cx.listener(|this, _: &ClickEvent, window, cx| {
            if this.can_close(window, cx) { window.remove_window(); }
        });
        let close_dot = window_dot(
            "tl-close",
            ChromeColors::TRAFFIC_CLOSE,
            "Close window",
            window,
            cx,
            close_window,
        );
        let min_dot = window_dot(
            "tl-minimize",
            ChromeColors::TRAFFIC_MINIMIZE,
            "Minimize window",
            window,
            cx,
            |_, window, _| window.minimize_window(),
        );
        let zoom_dot = window_dot(
            "tl-zoom",
            ChromeColors::TRAFFIC_ZOOM,
            "Zoom window",
            window,
            cx,
            |_, window, _| window.zoom_window(),
        );



        // Layer 1: Floating Coloured-Frost Command Bar (`top: 12, left: 12, right: 12, h: 48, R: 16`)
        apply_frost_glass(
            continuous(div(), Grid::BAR_RADIUS),
            cx,
            28.0,
            0.35,
        )
        .size_full()
        .p(px(8.))
        .border_1()
        .border_color(Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.07,
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        // Left zone (`flex_1`): Window controls + Document Setup button + Draggable Title & Status Dot
        .child(
            div()
                .flex_1()
                .min_w(px(176.))
                .h(px(Grid::CONTROL_H))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .px(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(close_dot)
                        .child(min_dot)
                        .child(zoom_dot),
                )
                .child(
                    Button::new("tb-view-navigator")
                        .w(px(Grid::CONTROL_H))
                        .h(px(Grid::CONTROL_H))
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Toggle document setup view")
                        .child(vector_icon(IconGlyph::Sidebar, 15., fg))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.inspector_open = true;
                            this.inspector_mode = match this.inspector_mode {
                                InspectorMode::Document => InspectorMode::Format,
                                InspectorMode::Format => InspectorMode::Document,
                            };
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("titlebar-drag-area")
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .flex()
                        .items_center()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _| {
                            if event.click_count >= 2 {
                                window.zoom_window();
                            } else {
                                window.start_window_move();
                            }
                        })
                        .child(if state.editing_title {
                            div()
                                .w(px(208.))
                                .child(self.title_field.clone())
                                .into_any_element()
                        } else {
                            div()
                                .id("doc-title-stack")
                                .h(px(Grid::CONTROL_H))
                                .px(px(8.))
                                .rounded(px(Grid::CONTROL_RADIUS))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(ChromeColors::CONTROL_BG)))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    let t = this.document.title.clone();
                                    this.title_field.update(cx, |tf, cx| {
                                        tf.set_text(&t, window, cx);
                                    });
                                    this.editing_title = true;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(GpuiFontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(state.title.clone()),
                                )
                                .child(
                                    Presence::new("save-status-presence", div().relative().flex().items_center())
                                        .entering(overlap_enter_effects())
                                        .exiting(overlap_exit_effects())
                                        .child(status_label, move |_, _| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .w(px(6.))
                                                        .h(px(6.))
                                                        .rounded_full()
                                                        .bg(rgb(status_hex)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(dim_fg)
                                                        .child(status_label),
                                                )
                                                .into_any_element()
                                        }),
                                )
                                .into_any_element()
                        }),
                ),
        )
        // Center zone (`auto`): Symmetric 32px-tall insertion & rich-block clusters (zero `"···"` tag!)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(68.)).child(add_strip))
                .child(
                    Button::new("tb-callout-btn")
                        .w(px(Grid::CONTROL_H))
                        .h(px(Grid::CONTROL_H))
                        .variant(ButtonVariant::Secondary)
                        .accessibility_label("Insert callout")
                        .child(vector_icon(IconGlyph::Comment, 15., purple_soft))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.insert_callout(window, cx);
                        })),
                )
                .child(
                    Button::new("tb-media-stage-btn")
                        .w(px(Grid::CONTROL_H))
                        .h(px(Grid::CONTROL_H))
                        .variant(if state.staging_open {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .accessibility_label("Insert and stage figure")
                        .child(media_icon)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            if matches!(this.image_staging, ImageStagingState::Staging { .. }) {
                                this.dispatch_image_staging(ImageStagingEvent::Cancel, window, cx);
                            } else {
                                let budget = this
                                    .doc_layout
                                    .remaining_page_space_pt(this.sel_head, &this.document);
                                this.dispatch_image_staging(
                                    ImageStagingEvent::Open {
                                        visual: ImageVisualKind::CircuitSchematic,
                                        caption: "Figure 1 — Four-stage MUX register".to_string(),
                                        budget,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        })),
                )
                .child(div().w(px(196.)).child(object_strip)),
        )
        // Right zone (`flex_1`): History + Save confirmation pulse + Sliding Inspector mode rail
        .child(
            div()
                .flex_1()
                .h(px(Grid::CONTROL_H))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(div().w(px(68.)).child(history_strip))
                .child(
                    div()
                        .relative()
                        .w(px(Grid::CONTROL_H))
                        .h(px(Grid::CONTROL_H))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(state.pulse, |wrap, p| {
                            let expand = 7.0 * p;
                            let alpha = (1.0 - p).clamp(0.0, 1.0) * 0.65;
                            wrap.child(
                                div()
                                    .absolute()
                                    .left(px(-expand))
                                    .top(px(-expand))
                                    .w(px(Grid::CONTROL_H + expand * 2.0))
                                    .h(px(Grid::CONTROL_H + expand * 2.0))
                                    .rounded(px(Grid::CONTROL_RADIUS + expand))
                                    .border_2()
                                    .border_color(rgb(ChromeColors::MINT).opacity(alpha)),
                            )
                        })
                        .child(
                            Button::new("tb-save-export")
                                .w(px(Grid::CONTROL_H))
                                .h(px(Grid::CONTROL_H))
                                .variant(ButtonVariant::Secondary)
                                .accessibility_label("Save document to vault")
                                .child(save_icon)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.flush_save(cx);
                                })),
                        ),
                )
                .child(mode_rail),
        )
        .into_any_element()
    }
}

impl Render for EditorShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Ok(theme) = Theme::try_global(cx) else {
            return div().child("Theme not initialized").into_any_element();
        };

        let theme_background = theme.colors.background;
        let fg = theme.colors.foreground;
        let muted_fg = theme.colors.muted_foreground;
        let purple = theme.colors.primary;

        // 1. Sync Wayland/CSD client inset + corner radii so OS blur/shadow matches our R=20 continuous shell
        //    with zero faint square window facade!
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

        // 2. Advance implicit physics:
        //    - Inspector seam width (`1:1` direct while held, spring on release)
        let shown_inspector_w = if matches!(self.seam_state, InspectorSeamState::Dragging { .. }) {
            self.inspector_width
        } else {
            self.inspector_width_anim
                .animate(self.inspector_width, move_transition(), window, cx)
        };
        let target_right_inset = if self.inspector_open {
            shown_inspector_w + Grid::CHROME_MARGIN * 2.0
        } else {
            0.0
        };
        let canvas_right_inset = window.animated(
            "canvas-right-inset",
            px(target_right_inset),
            move_transition(),
            cx,
        );

        //    - Save confirmation pulse (`PULSE_MS = 650ms` Mint `#5ED6A2` ring + `SaveArrow ↔ Check` crossfade)
        let pulse_progress = match &mut self.save_feedback {
            SaveFeedback::Idle => None,
            SaveFeedback::Confirming { ring } => {
                let p = ring.animate(
                    1.0,
                    Timing::new(Duration::from_millis(PULSE_MS), EASE_OUT),
                    window,
                    cx,
                );
                if ring.phase() == Phase::Ended {
                    self.save_feedback = SaveFeedback::Idle;
                    None
                } else {
                    Some(p)
                }
            }
        };

        //    - Staged figure curved arc-flight (`ARC_FLIGHT_MS = 300ms` via `MaterialRectArcTween`)
        let active_flight = if let Some(flight) = &mut self.figure_flight {
            let p = flight
                .progress
                .animate(1.0, entrance_transition(ARC_FLIGHT_MS), window, cx);
            if flight.progress.phase() == Phase::Ended {
                self.figure_flight = None;
                None
            } else {
                let target_bounds = self
                    .doc_layout
                    .rows
                    .iter()
                    .find_map(|r| match (&r.kind, r.block_idx == flight.block_idx) {
                        (VisualRowKind::Image { image_bounds, .. }, true) => Some(*image_bounds),
                        _ => None,
                    });
                Some((flight.block_idx, flight.visual, flight.from_bounds, target_bounds, p))
            }
        } else {
            None
        };
        let hidden_flight_block = active_flight.and_then(|(b_idx, _, _, tgt, _)| tgt.map(|_| b_idx));

        let is_doc_focused = self.doc_focus.is_focused(window);
        let (sel_start, sel_end) = self.ordered_selection();
        let staging_open = matches!(self.image_staging, ImageStagingState::Staging { .. });
        let cached_source = self.layout_source.as_ref().filter(|(doc, dpi)| {
            **doc == self.document && *dpi == window.scale_factor()
        });
        if cached_source.is_none() {
            self.document_counts = self.document.word_and_char_count();
        }
        let canvas_document = cached_source
            .map(|(doc, _)| doc.clone())
            .unwrap_or_else(|| Rc::new(self.document.clone()));
        let cached_layout = cached_source
            .filter(|_| self.doc_layout.scale == (f32::from(self.zoom_percent) / 100.).clamp(0.5, 2.5))
            .map(|_| self.doc_layout.clone());
        let paper_canvas = DocumentCanvas {
            shell: cx.entity().clone(),
            focus_handle: self.doc_focus.clone(),
            document: canvas_document,
            cached_layout: cached_layout.clone(),
            fonts: self.fonts.clone(),
            zoom_percent: self.zoom_percent,
            hidden_flight_block,
            edit_target: self.edit_target,
            band_caret: self.band_caret,
            hovered_band: self.hovered_band,
            show_caret: is_doc_focused,
            sel_start,
            sel_end,
            selection_color: purple.opacity(0.24),
            caret_color: purple,
        };
        let paper_view = window.use_keyed_state("cached-document-paper", cx, |_, _| {
            editor::PaperView(paper_canvas.clone())
        });
        let changed = !paper_view.read(cx).0.same_paint_inputs(&paper_canvas);
        paper_view.update(cx, |view, cx| {
            view.0 = paper_canvas;
            if changed {
                cx.notify();
            }
        });
        let paper = if let Some((layout, page)) = cached_layout.as_ref()
            .and_then(|layout| layout.pages.last().map(|page| (layout, page)))
        {
            let height = page.sheet_bounds.bottom() - layout.bounds.top() + px(64.);
            paper_view.cached(parallax::gpui::StyleRefinement::default()
                .w_full().min_w(page.sheet_bounds.size.width + px(48.)).h(height))
                .into_any_element()
        } else {
            paper_view.into_any_element()
        };
        let page_count = self.doc_layout.pages.len().max(1);
        let (word_count, _) = self.document_counts;

        let toolbar_state = ToolbarState {
            title: self.document.title.clone(),
            editing_title: self.editing_title,
            mode: self.inspector_open.then_some(self.inspector_mode),
            staging_open,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            status: self.save_status_meta(),
            pulse: pulse_progress,
            fg,
        };
        let owner = cx.entity();
        let toolbar = window.use_keyed_state("command-bar-view", cx, |_, _| Toolbar {
            owner, state: toolbar_state.clone(),
        });
        if toolbar.read(cx).state != toolbar_state {
            toolbar.update(cx, |toolbar, cx| {
                toolbar.state = toolbar_state;
                cx.notify();
            });
        }
        let command_bar = toolbar.cached(parallax::gpui::StyleRefinement::default()
            .absolute().top(px(Grid::CHROME_MARGIN)).left(px(Grid::CHROME_MARGIN))
            .right(px(Grid::CHROME_MARGIN)).h(px(Grid::BAR_HEIGHT)));
        let scroll_y = -self.canvas_scroll.offset().y.as_f32();

        // Layer 2: Bottom-left quiet floating Zoom & Document count bar (`bottom: 12, left: 12, h: 36, R: 12`)
        let bottom_hud = apply_frost_glass(
            continuous(div(), Grid::MENU_RADIUS),
            cx,
            24.0,
            0.35,
        )
        .absolute()
        .bottom(px(Grid::CHROME_MARGIN))
        .left(px(Grid::CHROME_MARGIN))
        .h(px(36.))
        .p(px(4.))
        .pr(px(12.))
        .border_1()
        .border_color(Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.06,
        })
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div().w(px(80.)).child(
                Select::new("toolbar-zoom-select", &self.zoom_select)
                    .w_full()
                    .size(ControlSize::Small)
                    .label("Zoom level")
                    .accessibility_id("toolbar-zoom-select"),
            ),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(muted_fg)
                .child(format!(
                    "{page_count} {} · {word_count} {}",
                    if page_count == 1 { "page" } else { "pages" },
                    if word_count == 1 { "word" } else { "words" },
                )),
        );

        // Layer 3: Floating Coloured-Frost Inspector Drawer (`top: 72, right: 12, bottom: 12, R: 20`)
        //          with 280ms ease-out entrance, 224ms (-20%) ease-in exit, and rubber-banded resize seam!
        let drawer_enter = Effects::new()
            .fade_in()
            .duration(Duration::from_millis(PANEL_IN_MS))
            .curve(EASE_OUT)
            .move_x(Some(px(shown_inspector_w + 20.0)), Some(px(0.)))
            .curve(motion::REBOUND);
        let drawer_exit = Effects::new()
            .fade_out()
            .duration(Duration::from_millis(PANEL_OUT_MS))
            .curve(EASE_IN)
            .move_x(Some(px(0.)), Some(px(shown_inspector_w + 20.0)));

        let view_drawer_host = cx.entity().clone();
        let inspector_content = self.inspector_content.clone();
        let seam_active = matches!(
            self.seam_state,
            InspectorSeamState::Hovered | InspectorSeamState::Dragging { .. }
        );
        let seam_dragging = matches!(self.seam_state, InspectorSeamState::Dragging { .. });
        let mut inspector_presence = Presence::new(
            "inspector-drawer-presence",
            div()
                .absolute()
                .top(px(Grid::INSPECTOR_TOP))
                .right(px(Grid::CHROME_MARGIN))
                .bottom(px(Grid::CHROME_MARGIN)),
        )
        .entering(drawer_enter)
        .exiting(drawer_exit);

        if self.inspector_open {
            if inspector_content.read(cx).width != shown_inspector_w {
                inspector_content.update(cx, |content, cx| {
                    content.width = shown_inspector_w;
                    cx.notify();
                });
            }
            inspector_presence = inspector_presence.child("inspector-drawer", move |win, cx_app| {
                let handle_h = win.animated(
                    "inspector-seam-pill-h",
                    px(if seam_dragging {
                        64.0
                    } else if seam_active {
                        52.0
                    } else {
                        36.0
                    }),
                    move_transition(),
                    cx_app,
                );
                let handle_color: Hsla = if seam_dragging {
                    rgb(ChromeColors::PURPLE).into()
                } else if seam_active {
                    rgb(ChromeColors::PURPLE_SOFT).opacity(0.65).into()
                } else {
                    Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 1.0,
                        a: 0.14,
                    }
                };

                let v_seam_down = view_drawer_host.clone();
                let v_seam_move = view_drawer_host.clone();
                div()
                    .relative()
                    .h_full()
                    .flex()
                    .flex_row()
                    // Interactive left resize seam (`14px` hit target, rubber-banded past bounds)
                    .child(
                        div()
                            .id("inspector-resize-seam")
                            .w(px(14.))
                            .h_full()
                            .mr(px(-6.))
                            .cursor_ew_resize()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                move |event: &MouseDownEvent, _, cx| {
                                    v_seam_down.update(cx, |s, cx| {
                                        s.seam_state = InspectorSeamState::Dragging {
                                            start_x: event.position.x.as_f32(),
                                            start_width: s.inspector_width,
                                        };
                                        cx.notify();
                                    });
                                },
                            )
                            .on_hover(move |hovered: &bool, _, cx| {
                                v_seam_move.update(cx, |s, cx| {
                                    if !matches!(s.seam_state, InspectorSeamState::Dragging { .. }) {
                                        s.seam_state = if *hovered {
                                            InspectorSeamState::Hovered
                                        } else {
                                            InspectorSeamState::Idle
                                        };
                                        cx.notify();
                                    }
                                });
                            })
                            .child(
                                div()
                                    .w(px(4.))
                                    .h(handle_h)
                                    .rounded_full()
                                    .bg(handle_color),
                            ),
                    )
                    // Floating Coloured-Frost Glass Panel (`304px` default, `16px` symmetric padding)
                    .child(
                        apply_frost_glass(
                            continuous(div(), Grid::INSPECTOR_RADIUS),
                            cx_app,
                            34.0,
                            1.0,
                        )
                        .w(px(shown_inspector_w))
                        .h_full()
                        .overflow_hidden()
                        .border_1()
                        .border_color(Hsla {
                            h: 0.0,
                            s: 0.0,
                            l: 1.0,
                            a: 0.07,
                        })
                        .flex()
                        .flex_col()
                        .child(
                            inspector_content.clone().cached(parallax::gpui::StyleRefinement::default().size_full()),
                        ),
                    )
                    .into_any_element()
            });
        }

        // Layer 4: Trigger-anchored Figure Staging Glass Sheet (`0.95` start scale, `200ms` in, `160ms` `-20%` out)
        let mut staging_presence = Presence::new(
            "image-staging-presence",
            div()
                .absolute()
                .top(px(68.))
                .left_0()
                .right_0()
                .flex()
                .justify_center(),
        )
        .entering(popover_enter_effects(point(px(0.), px(-10.))))
        .exiting(popover_exit_effects(point(px(0.), px(-10.))));

        if staging_open {
            let staged_snapshot = self.image_staging.clone();
            let view_stage_host = cx.entity().clone();
            staging_presence = staging_presence.child("staging-sheet", move |win, cx_app| {
                inspector::render_image_staging_panel(
                    &staged_snapshot,
                    view_stage_host.clone(),
                    muted_fg,
                    fg,
                    win,
                    cx_app,
                )
            });
        }

        // Inner continuous-corner window shell (`R = 20px` when windowed, `0px` when tiled/maximized)
        let shell_radius = if framed_csd { Grid::WINDOW_RADIUS } else { 0.0 };
        let inner_shell = apply_stage_backdrop(
            continuous(div(), shell_radius),
            cx,
            scroll_y,
        )
        .relative()
        .size_full()
        .overflow_hidden()
        .font_family(self.fonts.sans.clone())
        .text_color(fg)
        .when(framed_csd, |el| {
            el.border_1()
                .border_color(Hsla {
                    h: 0.0,
                    s: 0.0,
                    l: 1.0,
                    a: 0.07,
                })
        })
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            this.handle_mouse_move(event, window, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                this.is_dragging = false;
                if matches!(this.seam_state, InspectorSeamState::Dragging { .. }) {
                    this.seam_state = InspectorSeamState::Idle;
                    this.inspector_width = this
                        .inspector_width
                        .clamp(Grid::INSPECTOR_MIN_W, Grid::INSPECTOR_MAX_W);
                    cx.notify();
                }
            }),
        )
        // Global editor shortcuts
        .on_action(cx.listener(|this, _: &Undo, window, cx| this.undo(window, cx)))
        .on_action(cx.listener(|this, _: &Redo, window, cx| this.redo(window, cx)))
        .on_action(cx.listener(|this, _: &OpenDocumentCopy, window, cx| menus::pick_document(this.vault.clone(), window, cx)))
        .on_action(cx.listener(|this, _: &ExportDocument, window, cx| this.export(menus::ExportFormat::Document, window, cx)))
        .on_action(cx.listener(|this, _: &ExportText, window, cx| this.export(menus::ExportFormat::PlainText, window, cx)))
        .on_action(cx.listener(|this, _: &ShowVault, window, cx| match &this.vault {
            Some(vault) => cx.reveal_path(&vault.root().join("documents")),
            None => menus::show_error("Document vault unavailable", "The vault directory could not be opened.".into(), window, cx),
        }))
        .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| { this.inspector_open = !this.inspector_open; cx.notify(); }))
        .on_action(cx.listener(|_, _: &FullScreen, window, _| window.toggle_fullscreen()))
        .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| window.minimize_window()))
        .on_action(cx.listener(|_, _: &ZoomWindow, window, _| window.zoom_window()))
        .on_action(cx.listener(|this, _: &SaveDocument, _, cx| this.flush_save(cx)))
        .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
            if !this.document.blocks.is_empty() {
                this.edit_target = EditTarget::Body;
                this.sel_anchor = DocPos::default();
                this.sel_head = this.end_pos_of_block(this.document.blocks.len() - 1);
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
        .on_action(cx.listener(|this, _: &CutSelection, window, cx| {
            this.cut_selection(window, cx)
        }))
        .on_action(cx.listener(|this, _: &PasteClipboard, window, cx| {
            this.paste_clipboard(window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleBold, window, cx| {
            this.toggle_format_on_active(FormatFlag::Bold, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleItalic, window, cx| {
            this.toggle_format_on_active(FormatFlag::Italic, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleUnderline, window, cx| {
            this.toggle_format_on_active(FormatFlag::Underline, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleStrikethrough, window, cx| {
            this.toggle_format_on_active(FormatFlag::Strikethrough, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleInlineCode, window, cx| {
            this.toggle_format_on_active(FormatFlag::InlineCode, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ApplyHeading1, window, cx| {
            this.select_and_apply_style(StyleId::new("heading-1"), window, cx)
        }))
        .on_action(cx.listener(|this, _: &ApplyHeading2, window, cx| {
            this.select_and_apply_style(StyleId::new("heading-2"), window, cx)
        }))
        .on_action(cx.listener(|this, _: &ApplyHeading3, window, cx| {
            this.select_and_apply_style(StyleId::new("heading-3"), window, cx)
        }))
        .on_action(cx.listener(|this, _: &ApplyBody, window, cx| {
            this.select_and_apply_style(StyleId::new("body"), window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorUp, window, cx| {
            this.nav_vertical(-1, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorDown, window, cx| {
            this.nav_vertical(1, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorSelectUp, window, cx| {
            this.nav_vertical(-1, true, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorSelectDown, window, cx| {
            this.nav_vertical(1, true, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorHome, window, cx| {
            this.nav_line_edge(false, false, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorEnd, window, cx| {
            this.nav_line_edge(true, false, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorSelectHome, window, cx| {
            this.nav_line_edge(false, false, true, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorSelectEnd, window, cx| {
            this.nav_line_edge(true, false, true, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorDocHome, window, cx| {
            this.nav_line_edge(false, true, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &EditorDocEnd, window, cx| {
            this.nav_line_edge(true, true, false, window, cx)
        }))
        // Keep the canvas scrollbar inside the visible document area as the inspector resizes.
        .child(
            div()
                .absolute()
                .inset_0()
                .right(canvas_right_inset + px(4.))
                .top(px(4.))
                .bottom(px(4.))
                .overflow_hidden()
                .child(
                    ScrollView::new("canvas-scroll")
                        .size_full()
                        .track_scroll(&self.canvas_scroll)
                        .scrollbar(Scrollbars::Mode(ScrollbarMode::Scrolling))
                        .accessibility_label("Paginated document canvas")
                        .child(
                            div()
                                .id("paper-body")
                                .key_context("Editor")
                                .track_focus(&self.doc_focus)
                                .w_full()
                                .cursor_text()
                                .on_key_down(cx.listener(
                                    |this, event: &KeyDownEvent, window, cx| {
                                        this.handle_key_down(event, window, cx);
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                        this.handle_canvas_mouse_down(event, window, cx);
                                    }),
                                )
                                .child(paper),
                        ),
                ),
        )
        // Layer 1..4: Floating glass chrome islands
        .child(command_bar)
        .child(bottom_hud)
        .child(inspector_presence)
        .child(staging_presence)
        // Layer 5: Law #7 & #20 curved arc-flight overlay when placing a staged figure onto the sheet
        .when_some(
            active_flight.and_then(|(_, vis, from_b, tgt_b, p)| tgt_b.map(|to_b| (vis, from_b, to_b, p))),
            |shell, (vis, from_b, to_b, progress)| {
                let scale = (f32::from(self.zoom_percent) / 100.0).clamp(0.5, 2.5);
                let fly_bounds = arc_bounds(from_b, to_b, progress);
                shell.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, win, _| {
                            paint_vector_figure(fly_bounds, vis, scale, win);
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );

        div()
            .relative()
            .size_full()
            .p(csd_inset)
            .child(continuous(div(), shell_radius).size_full().overflow_hidden().bg(theme_background)
                .flex().flex_col()
                .child(div().flex_none().px(px(Grid::CHROME_MARGIN)).child(parallax_native_ui::AppMenuBar::new()))
                .child(div().relative().flex_1().min_h_0().child(inner_shell)))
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
                    |(edge, _, cursor, region)| region.absolute().occlude().cursor(cursor)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.start_window_resize(edge);
                        }),
                ))
            })
            .into_any_element()
    }
}

/// Subtle window control dot (`#282A33` neutral at rest, semantic tint on hover, `0.97` tactile press).
fn window_dot(
    id: &'static str,
    hover_hex: u32,
    label: &'static str,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> parallax::gpui::AnyElement {
    let held = window.use_keyed_state(SharedString::from(format!("{id}-held")), cx, |_, _| false);
    let is_held = *held.read(cx);
    let scale = window.animated(
        SharedString::from(format!("{id}-scale")),
        if is_held { PRESS_SCALE } else { 1.0_f32 },
        Timing::new(
            Duration::from_millis(if is_held { PRESS_IN_MS } else { PRESS_OUT_MS }),
            EASE_OUT,
        ),
        cx,
    );
    let dot_sz = 12.0 * scale;
    let pad = (12.0 - dot_sz) * 0.5;
    let tint: Rgba = rgb(hover_hex);
    let hd = held.clone();
    let hu = held.clone();

    div()
        .id(SharedString::from(id))
        .role(parallax::gpui::Role::Button)
        .aria_label(label)
        .w(px(12.))
        .h(px(12.))
        .p(px(pad))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            hd.update(cx, |v, cx| {
                *v = true;
                cx.notify();
            });
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            hu.update(cx, |v, cx| {
                *v = false;
                cx.notify();
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            held.update(cx, |v, cx| {
                *v = false;
                cx.notify();
            });
        })
        .on_click(on_click)
        .child(
            div()
                .size_full()
                .rounded_full()
                .bg(rgb(ChromeColors::CONTROL_HOVER))
                .hover(move |s| s.bg(tint)),
        )
        .into_any_element()
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let clamped = s.floor_char_boundary(idx.min(s.len()));
    s[..clamped]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let clamped = s.floor_char_boundary(idx.min(s.len()));
    s[clamped..]
        .chars()
        .next()
        .map(|c| clamped + c.len_utf8())
        .unwrap_or(s.len())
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
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, None),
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
        KeyBinding::new("cmd-up", EditorDocHome, Some("Editor")),
        KeyBinding::new("cmd-down", EditorDocEnd, Some("Editor")),
        KeyBinding::new("cmd-left", EditorHome, Some("Editor")),
        KeyBinding::new("cmd-right", EditorEnd, Some("Editor")),
    ]);

    match parallax::platform::behaviour::current_behaviour() {
        Ok(behaviour) => everyword_theme(&behaviour).set(cx),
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
    let vault = Vault::open(Vault::default_root());
    let restored = match &vault {
        Ok(storage) if scene.is_empty() => storage.latest_document().map_err(|e| e.to_string()),
        Err(error) => Err(error.to_string()),
        _ => Ok(None),
    };
    let (document, error) = match restored {
        Ok(doc) => (doc, None),
        Err(message) => (None, Some(message)),
    };
    let doc = document.unwrap_or_else(|| {
        let mut doc = match scene.as_str() {
                "rich" | "staging" => showcase_document(),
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
    open_document_window(doc, vault.ok(), &scene, error, cx);
}

fn open_document_window(
    document: Document,
    vault: Option<Vault>,
    scene: &str,
    error: Option<String>,
    cx: &mut App,
) -> Option<Entity<EditorShell>> {
    let bounds = Bounds::centered(None, size(px(1280.), px(900.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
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
    let mut editor = None;
    let opened = cx.open_window(options, |window, cx| {
        let shell = cx.new(|cx| {
            let mut s = EditorShell::with_vault(document, vault, window, cx);
            if scene == "staging" {
                s.open_image_staging_for_test(ImageVisualKind::CircuitSchematic, window, cx);
            }
            if scene == "multipage" {
                s.zoom_percent = 75;
                s.zoom_select
                    .update(cx, |zs, cx| zs.set_selected_index(Some(0), cx));
            }
            s
        });
        editor = Some(shell.clone());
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
    });
    if let Err(error) = opened {
        log::error!("cannot open everyword window: {error:#}");
        return None;
    }
    editor
}
