//! `everyword` application shell built the Parallax 0.6 way.
//!
//! Apple Pages-inspired facade with:
//! - Unified frosted-glass top bar (draggable area, Format inspector toggle, Min/Max/Close)
//! - Soft light-gray workspace with OS-natural rounded window corners
//! - Real `ScrollView` scrolling (mouse wheel, trackpad, draggable scrollbar) on canvas & inspector
//! - Real `TextField` live editing in every block + 3-column headers/footers, with `Enter`
//!   automatically flowing to the style's `next_style` (e.g., `Question` -> `Answer`) and focusing it.

mod inspector;
mod theme;

use std::collections::BTreeMap;

use everyword_core::{
    Block, BlockId, BlockKind, Document, FontWeight, StyleDef, StyleId, TemplateKind, TextAlign,
};
use everyword_store::{SaveEvent, SaveState, Vault, transition_save_state};
use parallax::gpui::{
    App, Bounds, ClickEvent, Context, Entity, FontWeight as GpuiFontWeight, Hsla, MouseButton,
    MouseDownEvent, ScrollHandle, Subscription, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions,
    div, prelude::*, px, rgb, size, transparent_black,
};
use parallax::widgets::text_field::{TextField, TextFieldEvent, TextFieldPart};
use parallax::widgets::{
    Appearance, Button, ButtonVariant, ControlSize, Root, ScrollView, Scrollbars, SegmentItem,
    SegmentedControl, Theme,
};

use crate::theme::{everyword_theme, frosted_backdrop};

/// Explicit state enum for the right-side Apple Pages Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Styles,
    Studio,
    Templates,
}

impl InspectorTab {
    const ALL: [(Self, &'static str); 3] = [
        (Self::Styles, "Styles"),
        (Self::Studio, "Studio"),
        (Self::Templates, "Templates"),
    ];

    fn index(self) -> usize {
        match self {
            Self::Styles => 0,
            Self::Studio => 1,
            Self::Templates => 2,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Studio,
            2 => Self::Templates,
            _ => Self::Styles,
        }
    }
}

/// Which 3-column header/footer cell a `TextField` edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BandSlot {
    HeaderLeft,
    HeaderCenter,
    HeaderRight,
    FooterLeft,
    FooterCenter,
    FooterRight,
}

/// Root view state for a single open document window.
pub struct EditorShell {
    pub(crate) document: Document,
    pub(crate) save_state: SaveState,
    inspector_tab: InspectorTab,
    inspector_open: bool,
    pub(crate) selected_style: StyleId,
    selected_block: Option<BlockId>,
    vault: Option<Vault>,
    pub(crate) saved_style_sets: Vec<String>,
    pub(crate) status_note: Option<String>,
    canvas_scroll: ScrollHandle,
    inspector_scroll: ScrollHandle,
    block_fields: BTreeMap<BlockId, Entity<TextField>>,
    band_fields: [Entity<TextField>; 6],
    _field_subs: Vec<Subscription>,
    _appearance_sync: Option<Subscription>,
}

impl EditorShell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let document = Document::sample_assignment();
        let selected_block = document.blocks.get(1).map(|b| b.id);
        let vault = Vault::open(Vault::default_root()).ok();
        let saved_style_sets = vault
            .as_ref()
            .and_then(|v| v.list_style_sets().ok())
            .unwrap_or_default();

        let appearance_sync = parallax::platform::behaviour::current_behaviour()
            .ok()
            .map(|row| {
                Theme::sync_system_appearance(window, cx, move |appearance| {
                    everyword_theme(appearance, &row)
                })
            });

        let mut field_subs = Vec::new();
        let band_fields = Self::build_band_fields(&document, window, cx, &mut field_subs);
        let mut block_fields = BTreeMap::new();
        for block in &document.blocks {
            let style = document.styles.get(&block.style);
            let field = Self::build_block_field(block, style, window, cx, &mut field_subs);
            block_fields.insert(block.id, field);
        }

        // Focus the first question block so typing works immediately on launch.
        if let Some(id) = selected_block
            && let Some(field) = block_fields.get(&id)
        {
            field.update(cx, |tf, cx| tf.focus(window, cx));
        }

        Self {
            document,
            save_state: SaveState::Saved { revision: 1 },
            inspector_tab: InspectorTab::Styles,
            inspector_open: true,
            selected_style: StyleId::new("question"),
            selected_block,
            vault,
            saved_style_sets,
            status_note: None,
            canvas_scroll: ScrollHandle::new(),
            inspector_scroll: ScrollHandle::new(),
            block_fields,
            band_fields,
            _field_subs: field_subs,
            _appearance_sync: appearance_sync,
        }
    }

    fn build_band_fields(
        doc: &Document,
        window: &mut Window,
        cx: &mut Context<Self>,
        subs: &mut Vec<Subscription>,
    ) -> [Entity<TextField>; 6] {
        let slots = [
            (BandSlot::HeaderLeft, "hdr-left", "Header left", &doc.header_footer.header.left),
            (BandSlot::HeaderCenter, "hdr-center", "Header center", &doc.header_footer.header.center),
            (BandSlot::HeaderRight, "hdr-right", "Header right", &doc.header_footer.header.right),
            (BandSlot::FooterLeft, "ftr-left", "Footer left", &doc.header_footer.footer.left),
            (BandSlot::FooterCenter, "ftr-center", "Footer center", &doc.header_footer.footer.center),
            (BandSlot::FooterRight, "ftr-right", "Footer right", &doc.header_footer.footer.right),
        ];

        slots.map(|(slot, id, placeholder, initial)| {
            let field = cx.new(|cx| {
                let mut tf = TextField::new(id, cx)
                    .placeholder(placeholder)
                    .part(TextFieldPart::Field, |s| {
                        s.bg(transparent_black())
                            .border_0()
                            .px(px(2.))
                            .py(px(1.))
                            .h(px(22.))
                    })
                    .part(TextFieldPart::Input, |s| {
                        s.text_color(rgb(0x4b5563)).text_xs()
                    })
                    .part(TextFieldPart::Placeholder, |s| s.text_color(rgb(0x9ca3af)))
                    .part(TextFieldPart::Caret, |s| s.bg(rgb(0x2563eb)));
                tf.set_text(initial, window, cx);
                tf
            });
            let sub = cx.subscribe(&field, move |this, field, event: &TextFieldEvent, cx| {
                if matches!(event, TextFieldEvent::Change) {
                    let text = field.read(cx).text().to_string();
                    match slot {
                        BandSlot::HeaderLeft => this.document.header_footer.header.left = text,
                        BandSlot::HeaderCenter => this.document.header_footer.header.center = text,
                        BandSlot::HeaderRight => this.document.header_footer.header.right = text,
                        BandSlot::FooterLeft => this.document.header_footer.footer.left = text,
                        BandSlot::FooterCenter => this.document.header_footer.footer.center = text,
                        BandSlot::FooterRight => this.document.header_footer.footer.right = text,
                    }
                    this.mark_dirty(cx);
                }
            });
            subs.push(sub);
            field
        })
    }

    fn build_block_field(
        block: &Block,
        style: Option<&StyleDef>,
        window: &mut Window,
        cx: &mut Context<Self>,
        subs: &mut Vec<Subscription>,
    ) -> Entity<TextField> {
        let block_id = block.id;
        let is_code = matches!(block.kind, BlockKind::Code(_));
        let initial = block.plain_text();
        let placeholder = if is_code { "Write code..." } else { "Type here..." };
        let ink_rgb = style.map(|s| s.text_rgb).unwrap_or(0x1f2937);
        let font_size = style.map(|s| s.font_size_pt).unwrap_or(11.5);
        let weight = style.map(|s| map_weight(s.font_weight)).unwrap_or(GpuiFontWeight::NORMAL);

        let field = cx.new(|cx| {
            let mut tf = TextField::new(format!("block-input-{}", block_id.0), cx)
                .placeholder(placeholder)
                .part(TextFieldPart::Field, |s| {
                    s.bg(transparent_black())
                        .border_0()
                        .px(px(0.))
                        .py(px(2.))
                })
                .part(TextFieldPart::Input, move |s| {
                    s.text_color(rgb(ink_rgb))
                        .text_size(px(font_size))
                        .font_weight(weight)
                })
                .part(TextFieldPart::Placeholder, |s| s.text_color(rgb(0x9ca3af)))
                .part(TextFieldPart::Caret, |s| s.bg(rgb(0x2563eb)));
            if is_code {
                tf = tf.multi_line(2, Some(24), None);
            }
            tf.set_text(&initial, window, cx);
            tf
        });

        let sub = cx.subscribe_in(&field, window, move |this, field, event: &TextFieldEvent, window, cx| {
            match event {
                TextFieldEvent::Focus => {
                    this.selected_block = Some(block_id);
                    if let Some(b) = this.document.blocks.iter().find(|b| b.id == block_id) {
                        this.selected_style = b.style.clone();
                    }
                    cx.notify();
                }
                TextFieldEvent::Change => {
                    let text = field.read(cx).text().to_string();
                    let _ = this.document.set_block_text(block_id, text);
                    this.mark_dirty(cx);
                }
                TextFieldEvent::Submit => {
                    this.insert_next_block_and_focus(block_id, window, cx);
                }
                _ => {}
            }
        });
        subs.push(sub);
        field
    }

    fn rebuild_all_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._field_subs.clear();
        self.block_fields.clear();
        self.band_fields =
            Self::build_band_fields(&self.document, window, cx, &mut self._field_subs);
        for block in &self.document.blocks {
            let style = self.document.styles.get(&block.style);
            let field = Self::build_block_field(block, style, window, cx, &mut self._field_subs);
            self.block_fields.insert(block.id, field);
        }
        if let Some(id) = self.selected_block
            && let Some(field) = self.block_fields.get(&id)
        {
            field.update(cx, |tf, cx| tf.focus(window, cx));
        }
    }

    fn insert_next_block_and_focus(
        &mut self,
        after_id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(new_id) = self.document.insert_next_block_after(after_id)
            && let Some(new_block) = self.document.blocks.iter().find(|b| b.id == new_id).cloned()
        {
            let style = self.document.styles.get(&new_block.style);
            let field =
                Self::build_block_field(&new_block, style, window, cx, &mut self._field_subs);
            field.update(cx, |tf, cx| tf.focus(window, cx));
            self.block_fields.insert(new_id, field);
            self.selected_block = Some(new_id);
            self.selected_style = new_block.style;
            self.mark_dirty(cx);
        }
    }

    fn insert_code_block_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(new_id) = self
            .document
            .push_code_block("rust", "// new code block", true)
            && let Some(new_block) = self.document.blocks.iter().find(|b| b.id == new_id).cloned()
        {
            let style = self.document.styles.get(&new_block.style);
            let field =
                Self::build_block_field(&new_block, style, window, cx, &mut self._field_subs);
            field.update(cx, |tf, cx| tf.focus(window, cx));
            self.block_fields.insert(new_id, field);
            self.selected_block = Some(new_id);
            self.selected_style = StyleId::new("code");
            self.mark_dirty(cx);
        }
    }

    fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::Edited);
        cx.notify();
    }

    pub(crate) fn select_and_apply_style(
        &mut self,
        id: StyleId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_style = id.clone();
        if let Some(block_id) = self.selected_block {
            let _ = self.document.set_block_style(block_id, id);
            self.rebuild_all_fields(window, cx);
            self.mark_dirty(cx);
        } else {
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
        if let Some(def) = self.document.styles.get_mut(id) {
            f(def);
            self.rebuild_all_fields(window, cx);
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn cycle_next_style(
        &mut self,
        id: &StyleId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<StyleId> = self.document.styles.iter().map(|s| s.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let current_next = self
            .document
            .styles
            .get(id)
            .and_then(|s| s.next_style.clone());
        let next = match current_next {
            None => Some(ids[0].clone()),
            Some(ref cur) => ids
                .iter()
                .position(|candidate| candidate == cur)
                .and_then(|idx| ids.get(idx + 1).cloned()),
        };
        self.mutate_style(id, window, cx, |def| def.next_style = next);
    }

    pub(crate) fn create_custom_style_from_selection(&mut self, cx: &mut Context<Self>) {
        let base = self.selected_style.clone();
        let next_num = self.document.styles.iter().filter(|s| !s.built_in).count() + 1;
        let name = format!("Custom Style {next_num}");
        if let Ok(new_id) = self.document.styles.create_custom(name, &base) {
            self.selected_style = new_id;
            self.inspector_tab = InspectorTab::Studio;
            self.status_note = Some("Created custom style".to_string());
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn delete_selected_custom_style(&mut self, cx: &mut Context<Self>) {
        let target = self.selected_style.clone();
        if self.document.styles.remove(&target).is_ok() {
            for block in &mut self.document.blocks {
                if block.style == target {
                    block.style = StyleId::new("body");
                }
            }
            self.selected_style = StyleId::new("body");
            self.status_note = Some("Deleted custom style".to_string());
            self.mark_dirty(cx);
        }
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
            self.document.styles = set;
            self.status_note = Some(format!("Applied vault set '{slug}'"));
            self.rebuild_all_fields(window, cx);
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn load_template(
        &mut self,
        template: TemplateKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.document = Document::from_template(template);
        self.selected_block = self.document.blocks.first().map(|b| b.id);
        self.selected_style = self
            .document
            .blocks
            .first()
            .map(|b| b.style.clone())
            .unwrap_or_else(|| StyleId::new("body"));
        self.status_note = Some(format!("Loaded {} template", template.label()));
        self.rebuild_all_fields(window, cx);
        self.mark_dirty(cx);
    }

    fn flush_save(&mut self, cx: &mut Context<Self>) {
        let rev = match self.save_state {
            SaveState::Saved { revision }
            | SaveState::Dirty { revision }
            | SaveState::Saving { revision }
            | SaveState::Failed { revision, .. } => revision,
        };
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::FlushStarted);
        let outcome = match &self.vault {
            Some(vault) => vault.save_document(&self.document).map(|_| ()),
            None => Ok(()),
        };
        self.save_state = match outcome {
            Ok(()) => transition_save_state(
                self.save_state.clone(),
                SaveEvent::FlushSucceeded {
                    flushed_revision: rev,
                },
            ),
            Err(err) => transition_save_state(
                self.save_state.clone(),
                SaveEvent::FlushFailed {
                    reason: err.to_string(),
                },
            ),
        };
        cx.notify();
    }

    fn save_label(&self) -> String {
        match &self.save_state {
            SaveState::Saved { revision } => format!("Saved · r{revision}"),
            SaveState::Dirty { revision } => format!("Save · r{revision}"),
            SaveState::Saving { revision } => format!("Saving · r{revision}"),
            SaveState::Failed { .. } => "Retry Save".to_string(),
        }
    }
}

impl Render for EditorShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Ok(theme) = Theme::try_global(cx) else {
            return div().child("Theme not initialized").into_any_element();
        };

        let bg = theme.colors.background;
        let surface = theme.colors.surface;
        let fg = theme.colors.foreground;
        let muted_fg = theme.colors.muted_foreground;
        let border = theme.colors.border;
        let primary = theme.colors.primary;
        let bg_glass = frosted_backdrop(bg, 22., 0.20);
        let container_glass = frosted_backdrop(surface, 18., 0.28);
        let is_dirty = matches!(
            self.save_state,
            SaveState::Dirty { .. } | SaveState::Failed { .. }
        );
        let is_maximized = window.is_maximized();

        let prefixes = self.document.resolved_prefixes();
        let view = cx.entity().clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(!is_maximized, |el| {
                el.rounded(px(12.)).border_1().border_color(border)
            })
            .backdrop(bg_glass)
            .text_color(fg)
            // Apple Pages-style unified top bar (46px): draggable title, actions, Format toggle, window controls
            .child(
                div()
                    .h(px(46.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .backdrop(container_glass)
                    .border_b_1()
                    .border_color(border)
                    // Draggable title & empty top-bar area (hold to drag, double-click to maximize)
                    .child(
                        div()
                            .id("titlebar-drag-area")
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _| {
                                if event.click_count >= 2 {
                                    window.zoom_window();
                                } else {
                                    window.start_window_move();
                                }
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(GpuiFontWeight::SEMIBOLD)
                                    .child(self.document.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(format!("· {}", self.document.styles.name)),
                            ),
                    )
                    // Apple Pages-style center/right insertion & save actions
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::new("add-next-block")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Secondary)
                                    .accessibility_label("Insert next block using flow rule")
                                    .child("+ Block")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let anchor = this
                                            .selected_block
                                            .or_else(|| this.document.blocks.last().map(|b| b.id));
                                        if let Some(after_id) = anchor {
                                            this.insert_next_block_and_focus(after_id, window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("add-code-block")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Insert in-house code block")
                                    .child("+ Code")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.insert_code_block_and_focus(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("save-doc")
                                    .size(ControlSize::Small)
                                    .variant(if is_dirty {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .accessibility_label("Save document to local vault")
                                    .child(self.save_label())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.flush_save(cx);
                                    })),
                            )
                            .child(
                                Button::new("toggle-inspector")
                                    .size(ControlSize::Small)
                                    .variant(if self.inspector_open {
                                        ButtonVariant::Secondary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .accessibility_label("Toggle Format Inspector sidebar")
                                    .child("Format")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.inspector_open = !this.inspector_open;
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Hairline separator before window controls
                    .child(div().w(px(1.)).h(px(18.)).bg(border))
                    // Minimize, Maximize/Restore, Close window controls
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("win-minimize")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Minimize window")
                                    .child("−")
                                    .on_click(|_: &ClickEvent, window, _| {
                                        window.minimize_window();
                                    }),
                            )
                            .child(
                                Button::new("win-maximize")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label(if is_maximized {
                                        "Restore window"
                                    } else {
                                        "Maximize window"
                                    })
                                    .child(if is_maximized { "❐" } else { "□" })
                                    .on_click(|_: &ClickEvent, window, _| {
                                        window.zoom_window();
                                    }),
                            )
                            .child(
                                Button::new("win-close")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Danger)
                                    .accessibility_label("Close window")
                                    .child("×")
                                    .on_click(|_: &ClickEvent, window, _| {
                                        window.remove_window();
                                    }),
                            ),
                    ),
            )
            // Main split: scrollable paginated canvas + collapsible fixed-width Format Inspector
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    // Scrollable paginated document canvas
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .min_w(px(0.))
                            .overflow_hidden()
                            .child(
                                ScrollView::new("canvas-scroll")
                                    .size_full()
                                    .track_scroll(&self.canvas_scroll)
                                    .scrollbar(Scrollbars::Auto)
                                    .accessibility_label("Document canvas")
                                    .child(
                                        div()
                                            .w_full()
                                            .py(px(32.))
                                            .px(px(40.))
                                            .flex()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w(px(self.document.page_setup.width_pt))
                                                    .min_h(px(self.document.page_setup.height_pt))
                                                    .rounded(px(3.))
                                                    .bg(rgb(0xffffff))
                                                    .shadow_md()
                                                    .border_1()
                                                    .border_color(border)
                                                    // Apple Pages 1-inch margin feel (56px horizontal, 40px vertical)
                                                    .px(px(56.))
                                                    .py(px(40.))
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .gap(px(20.))
                                                    // Editable 3-column Header (Apple Pages style)
                                                    .child(render_three_column_band(
                                                        &self.band_fields[0..3],
                                                        border,
                                                        true,
                                                    ))
                                                    // Editable document body blocks
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(8.))
                                                            .children(
                                                                self.document
                                                                    .blocks
                                                                    .iter()
                                                                    .zip(prefixes)
                                                                    .map(|(block, prefix)| {
                                                                        let style = self
                                                                            .document
                                                                            .styles
                                                                            .get(&block.style);
                                                                        let is_selected = self
                                                                            .selected_block
                                                                            == Some(block.id);
                                                                        let field = self
                                                                            .block_fields
                                                                            .get(&block.id)
                                                                            .cloned();
                                                                        render_block(
                                                                            block,
                                                                            style,
                                                                            prefix.as_deref(),
                                                                            field,
                                                                            is_selected,
                                                                            primary,
                                                                        )
                                                                    }),
                                                            ),
                                                    )
                                                    // Editable 3-column Footer (Apple Pages style)
                                                    .child(render_three_column_band(
                                                        &self.band_fields[3..6],
                                                        border,
                                                        false,
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    // Collapsible Apple Pages fixed-width Format Inspector (272px, scrollable)
                    .when(self.inspector_open, |row| {
                        row.child(
                            div()
                                .w(px(272.))
                                .min_h(px(0.))
                                .overflow_hidden()
                                .backdrop(container_glass)
                                .border_l_1()
                                .border_color(border)
                                .flex()
                                .flex_col()
                                // Fixed top segmented bar inside inspector
                                .child(
                                    div()
                                        .p(px(12.))
                                        .border_b_1()
                                        .border_color(border)
                                        .child(
                                            SegmentedControl::new("inspector-tabs")
                                                .segments(
                                                    InspectorTab::ALL
                                                        .iter()
                                                        .map(|(_, label)| SegmentItem::new(*label)),
                                                )
                                                .selected(Some(self.inspector_tab.index()))
                                                .accessibility_label("Inspector tabs")
                                                .on_change(move |index, _, cx| {
                                                    view.update(cx, |this, cx| {
                                                        this.inspector_tab =
                                                            InspectorTab::from_index(index);
                                                        cx.notify();
                                                    });
                                                }),
                                        ),
                                )
                                // Scrollable inspector body
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h(px(0.))
                                        .overflow_hidden()
                                        .child(
                                            ScrollView::new("inspector-scroll")
                                                .size_full()
                                                .track_scroll(&self.inspector_scroll)
                                                .scrollbar(Scrollbars::Auto)
                                                .accessibility_label("Format inspector")
                                                .child(div().p(px(12.)).child(
                                                    match self.inspector_tab {
                                                        InspectorTab::Styles => {
                                                            inspector::render_styles_tab(
                                                                self, muted_fg, primary, border, cx,
                                                            )
                                                        }
                                                        InspectorTab::Studio => {
                                                            inspector::render_studio_tab(
                                                                self, muted_fg, border, cx,
                                                            )
                                                        }
                                                        InspectorTab::Templates => {
                                                            inspector::render_templates_tab(
                                                                self, muted_fg, border, cx,
                                                            )
                                                        }
                                                    },
                                                )),
                                        ),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn render_three_column_band(
    fields: &[Entity<TextField>],
    border: Hsla,
    is_header: bool,
) -> parallax::gpui::Div {
    let row = div()
        .w_full()
        .py(px(4.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .text_xs()
        .child(div().flex_1().child(fields[0].clone()))
        .child(div().flex_1().child(fields[1].clone()))
        .child(div().flex_1().child(fields[2].clone()));

    if is_header {
        row.border_b_1().border_color(border)
    } else {
        row.border_t_1().border_color(border)
    }
}

fn render_block(
    block: &Block,
    style: Option<&StyleDef>,
    prefix: Option<&str>,
    field: Option<Entity<TextField>>,
    is_selected: bool,
    primary: Hsla,
) -> parallax::gpui::Div {
    let mut container = div().w_full().flex().flex_col().rounded(px(4.));

    if let Some(def) = style {
        container = container
            .text_size(px(def.font_size_pt))
            .text_color(rgb(def.text_rgb))
            .font_weight(map_weight(def.font_weight));

        container = match def.align {
            TextAlign::Left | TextAlign::Justify => container.items_start(),
            TextAlign::Center => container.items_center(),
            TextAlign::Right => container.items_end(),
        };

        if let Some(bg) = def.decoration.background_rgb {
            container = container.bg(rgb(bg));
        }
        if def.decoration.padding_pt > 0.0 {
            container = container.p(px(def.decoration.padding_pt));
        }
        if let Some(accent) = def.decoration.left_accent_rgb {
            container = container
                .border_l(px(def.decoration.left_accent_pt))
                .border_color(rgb(accent));
        } else if let Some(border_rgb) = def.decoration.border_rgb {
            container = container
                .border(px(def.decoration.border_pt))
                .border_color(rgb(border_rgb));
        }
    }

    if is_selected {
        container = container.border_1().border_color(primary);
    }

    match &block.kind {
        BlockKind::Paragraph { .. } => {
            let mut row = div().w_full().flex().flex_row().items_baseline().gap(px(4.));
            if let Some(p) = prefix {
                row = row.child(div().flex_shrink_0().child(p.to_string()));
            }
            if let Some(tf) = field {
                row = row.child(div().flex_1().min_w(px(0.)).child(tf));
            }
            container.child(row)
        }
        BlockKind::Code(code) => {
            let mut col = container.gap(px(4.)).child(
                div()
                    .text_xs()
                    .text_color(rgb(0x6b7280))
                    .child(code.language.clone()),
            );
            if let Some(tf) = field {
                col = col.child(div().w_full().child(tf));
            }
            col
        }
        BlockKind::Image(img) => container.child(format!(
            "[Image: {} ({:.0}x{:.0} pt)]",
            img.alt_text, img.display_width_pt, img.display_height_pt
        )),
        BlockKind::Divider => container.h(px(1.)).bg(rgb(0xd1d5db)),
    }
}

fn map_weight(weight: FontWeight) -> GpuiFontWeight {
    match weight {
        FontWeight::Regular => GpuiFontWeight::NORMAL,
        FontWeight::Medium => GpuiFontWeight::MEDIUM,
        FontWeight::SemiBold => GpuiFontWeight::SEMIBOLD,
        FontWeight::Bold => GpuiFontWeight::BOLD,
    }
}

/// Initializes Parallax widgets and applies `everyword`'s unified frosted-glass theme.
pub fn launch(cx: &mut App) {
    parallax::widgets::init(cx);
    match parallax::platform::behaviour::current_behaviour() {
        Ok(behaviour) => everyword_theme(Appearance::Light, &behaviour).set(cx),
        Err(error) => log::error!("cannot resolve platform behaviour: {error}"),
    }
    cx.activate(true);
}

/// Opens the primary `everyword` window wrapped in [`Root`] with frosted blurred background.
pub fn open_window(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1160.), px(860.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("everyword".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        let shell = cx.new(|cx| EditorShell::new(window, cx));
        cx.new(|cx| Root::new(shell, window, cx))
    });
    if let Err(error) = opened {
        log::error!("cannot open everyword window: {error:#}");
    }
}
