//! `everyword` application shell — continuous Apple Pages / Google Docs word processor on
//! `xuckless/parallax` 0.6.

mod editor;
mod inspector;
mod theme;

use std::ops::Range;

use everyword_core::{
    BlockKind, DocPos, Document, EditHistory, FormatFlag, StyleDef, StyleId, TemplateKind,
    TextFormat,
};
use everyword_store::{SaveEvent, SaveState, Vault, transition_save_state};
use parallax::gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight as GpuiFontWeight, Hsla, KeyBinding, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, Subscription,
    TitlebarOptions, UTF16Selection, Window, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowDecorations, WindowOptions, div, prelude::*, px, rgb, size,
    transparent_black,
};
use parallax::widgets::text_field::{TextField, TextFieldEvent, TextFieldPart};
use parallax::widgets::{
    Appearance, Button, ButtonVariant, ControlSize, Root, ScrollView, Scrollbars, SegmentItem,
    SegmentedControl, Theme,
};

use crate::editor::{DocumentCanvas, DocumentLayout, FontFamilies, word_range_at};
use crate::theme::{everyword_theme, frosted_backdrop};

parallax::gpui::actions!(
    everyword,
    [
        Undo,
        Redo,
        SaveDocument,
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
        ApplyBody
    ]
);

/// Explicit state enum for the right-side Apple Pages Format Inspector.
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
    history: EditHistory,
    pub(crate) save_state: SaveState,
    inspector_tab: InspectorTab,
    inspector_open: bool,
    pub(crate) selected_style: StyleId,
    /// Continuous document selection (can span any number of paragraphs seamlessly).
    sel_anchor: DocPos,
    sel_head: DocPos,
    marked_range: Option<Range<usize>>,
    is_dragging: bool,
    caret_visible: bool,
    doc_focus: FocusHandle,
    fonts: FontFamilies,
    pub(crate) doc_layout: DocumentLayout,
    vault: Option<Vault>,
    pub(crate) saved_style_sets: Vec<String>,
    pub(crate) status_note: Option<String>,
    canvas_scroll: ScrollHandle,
    inspector_scroll: ScrollHandle,
    band_fields: [Entity<TextField>; 6],
    _band_subs: Vec<Subscription>,
    _appearance_sync: Option<Subscription>,
}

impl Focusable for EditorShell {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.doc_focus.clone()
    }
}

impl EditorShell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Start with a clean, flowing Essay-like word-processor document (no boxed cards!).
        let document = Document::from_template(TemplateKind::Essay);
        let fonts = FontFamilies::resolve(cx);
        let initial_pos = document
            .blocks
            .last()
            .map(|b| DocPos {
                block_idx: document.blocks.len() - 1,
                offset: b.plain_text().len(),
            })
            .unwrap_or_default();
        let initial_style = document
            .blocks
            .get(initial_pos.block_idx)
            .map(|b| b.style.clone())
            .unwrap_or_else(|| StyleId::new("body"));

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

        let mut band_subs = Vec::new();
        let band_fields = Self::build_band_fields(&document, window, cx, &mut band_subs);
        let doc_focus = cx.focus_handle();
        window.focus(&doc_focus, cx);

        // Blink the caret every 530ms while the document canvas has focus.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(530))
                    .await;
                let keep_going = this
                    .update(cx, |shell, cx| {
                        shell.caret_visible = !shell.caret_visible;
                        cx.notify();
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        Self {
            document,
            history: EditHistory::new(100),
            save_state: SaveState::Saved { revision: 1 },
            inspector_tab: InspectorTab::Styles,
            inspector_open: true,
            selected_style: initial_style,
            sel_anchor: initial_pos,
            sel_head: initial_pos,
            marked_range: None,
            is_dragging: false,
            caret_visible: true,
            doc_focus,
            fonts,
            doc_layout: DocumentLayout::default(),
            vault,
            saved_style_sets,
            status_note: None,
            canvas_scroll: ScrollHandle::new(),
            inspector_scroll: ScrollHandle::new(),
            band_fields,
            _band_subs: band_subs,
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
                        s.text_color(rgb(0x6b7280)).text_xs()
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

    fn ordered_selection(&self) -> (DocPos, DocPos) {
        if self.sel_anchor <= self.sel_head {
            (self.sel_anchor, self.sel_head)
        } else {
            (self.sel_head, self.sel_anchor)
        }
    }

    fn sync_selected_style(&mut self) {
        if let Some(block) = self.document.blocks.get(self.sel_head.block_idx) {
            self.selected_style = block.style.clone();
        }
    }

    fn set_caret(&mut self, pos: DocPos) {
        self.sel_anchor = pos;
        self.sel_head = pos;
        self.marked_range = None;
        self.caret_visible = true;
        self.sync_selected_style();
    }

    fn clamp_selection(&mut self) {
        if self.document.blocks.is_empty() {
            self.sel_anchor = DocPos::default();
            self.sel_head = DocPos::default();
            return;
        }
        let max_idx = self.document.blocks.len() - 1;
        let clamp = |p: DocPos| {
            let idx = p.block_idx.min(max_idx);
            let len = self.document.blocks[idx].plain_text().len();
            DocPos {
                block_idx: idx,
                offset: p.offset.min(len),
            }
        };
        self.sel_anchor = clamp(self.sel_anchor);
        self.sel_head = clamp(self.sel_head);
        self.sync_selected_style();
    }

    fn active_block_text(&self) -> String {
        self.document
            .blocks
            .get(self.sel_head.block_idx)
            .map(|b| b.plain_text())
            .unwrap_or_default()
    }

    fn handle_canvas_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.doc_focus, cx);
        let pos = self.doc_layout.pos_for_point(event.position);
        self.marked_range = None;
        self.caret_visible = true;

        if event.click_count >= 3 {
            let len = self
                .document
                .blocks
                .get(pos.block_idx)
                .map(|b| b.plain_text().len())
                .unwrap_or(0);
            self.sel_anchor = DocPos {
                block_idx: pos.block_idx,
                offset: 0,
            };
            self.sel_head = DocPos {
                block_idx: pos.block_idx,
                offset: len,
            };
            self.is_dragging = false;
        } else if event.click_count == 2 {
            let text = self
                .document
                .blocks
                .get(pos.block_idx)
                .map(|b| b.plain_text())
                .unwrap_or_default();
            let range = word_range_at(&text, pos.offset);
            self.sel_anchor = DocPos {
                block_idx: pos.block_idx,
                offset: range.start,
            };
            self.sel_head = DocPos {
                block_idx: pos.block_idx,
                offset: range.end,
            };
            self.is_dragging = false;
        } else if event.modifiers.shift {
            self.sel_head = pos;
            self.is_dragging = true;
        } else {
            self.sel_anchor = pos;
            self.sel_head = pos;
            self.is_dragging = true;
        }
        self.sync_selected_style();
        cx.notify();
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.is_dragging {
            return;
        }
        self.sel_head = self.doc_layout.pos_for_point(event.position);
        self.sync_selected_style();
        cx.notify();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
            return;
        }
        if self.document.blocks.is_empty() {
            return;
        }

        let shift = event.keystroke.modifiers.shift;
        let (start, end) = self.ordered_selection();
        let cur_idx = self.sel_head.block_idx.min(self.document.blocks.len() - 1);
        let cur_text = self.document.blocks[cur_idx].plain_text();
        let is_code = matches!(self.document.blocks[cur_idx].kind, BlockKind::Code(_));

        match event.keystroke.key.as_str() {
            "left" => {
                cx.stop_propagation();
                if !shift && start < end {
                    self.set_caret(start);
                } else if self.sel_head.offset > 0 {
                    let prev = prev_char_boundary(&cur_text, self.sel_head.offset);
                    let next_pos = DocPos {
                        block_idx: cur_idx,
                        offset: prev,
                    };
                    if shift {
                        self.sel_head = next_pos;
                        self.sync_selected_style();
                    } else {
                        self.set_caret(next_pos);
                    }
                } else if cur_idx > 0 {
                    let prev_len = self.document.blocks[cur_idx - 1].plain_text().len();
                    let next_pos = DocPos {
                        block_idx: cur_idx - 1,
                        offset: prev_len,
                    };
                    if shift {
                        self.sel_head = next_pos;
                        self.sync_selected_style();
                    } else {
                        self.set_caret(next_pos);
                    }
                }
                cx.notify();
            }
            "right" => {
                cx.stop_propagation();
                if !shift && start < end {
                    self.set_caret(end);
                } else if self.sel_head.offset < cur_text.len() {
                    let next = next_char_boundary(&cur_text, self.sel_head.offset);
                    let next_pos = DocPos {
                        block_idx: cur_idx,
                        offset: next,
                    };
                    if shift {
                        self.sel_head = next_pos;
                        self.sync_selected_style();
                    } else {
                        self.set_caret(next_pos);
                    }
                } else if cur_idx + 1 < self.document.blocks.len() {
                    let next_pos = DocPos {
                        block_idx: cur_idx + 1,
                        offset: 0,
                    };
                    if shift {
                        self.sel_head = next_pos;
                        self.sync_selected_style();
                    } else {
                        self.set_caret(next_pos);
                    }
                }
                cx.notify();
            }
            "home" => {
                cx.stop_propagation();
                let target = DocPos {
                    block_idx: cur_idx,
                    offset: 0,
                };
                if shift {
                    self.sel_head = target;
                } else {
                    self.set_caret(target);
                }
                cx.notify();
            }
            "end" => {
                cx.stop_propagation();
                let target = DocPos {
                    block_idx: cur_idx,
                    offset: cur_text.len(),
                };
                if shift {
                    self.sel_head = target;
                } else {
                    self.set_caret(target);
                }
                cx.notify();
            }
            "up" | "down" => {
                cx.stop_propagation();
                let delta = if event.keystroke.key == "up" { -1.0 } else { 1.0 };
                let (origin, lh) = self.doc_layout.caret_geometry(self.sel_head);
                let target_pt = Point::new(origin.x, origin.y + lh * delta + lh * 0.4);
                let next_pos = self.doc_layout.pos_for_point(target_pt);
                if shift {
                    self.sel_head = next_pos;
                    self.sync_selected_style();
                } else {
                    self.set_caret(next_pos);
                }
                cx.notify();
            }
            "enter" => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                let pos = if start < end {
                    self.document.delete_doc_range(start, end)
                } else {
                    start
                };
                let block_id = self.document.blocks[pos.block_idx].id;
                if shift || is_code {
                    if let Ok(caret) = self.document.replace_range(block_id, pos.offset..pos.offset, "\n") {
                        self.set_caret(DocPos {
                            block_idx: pos.block_idx,
                            offset: caret,
                        });
                        self.mark_dirty(cx);
                    }
                } else if self.document.split_block_at(block_id, pos.offset).is_ok() {
                    self.set_caret(DocPos {
                        block_idx: pos.block_idx + 1,
                        offset: 0,
                    });
                    self.mark_dirty(cx);
                }
            }
            "backspace" => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                if start < end {
                    let caret = self.document.delete_doc_range(start, end);
                    self.set_caret(caret);
                    self.mark_dirty(cx);
                } else if start.offset > 0 {
                    let prev = prev_char_boundary(&cur_text, start.offset);
                    let block_id = self.document.blocks[start.block_idx].id;
                    if let Ok(caret) = self.document.replace_range(block_id, prev..start.offset, "") {
                        self.set_caret(DocPos {
                            block_idx: start.block_idx,
                            offset: caret,
                        });
                        self.mark_dirty(cx);
                    }
                } else if start.block_idx > 0 {
                    let block_id = self.document.blocks[start.block_idx].id;
                    if let Ok(Some((_, join_off))) = self.document.merge_with_previous(block_id) {
                        self.set_caret(DocPos {
                            block_idx: start.block_idx - 1,
                            offset: join_off,
                        });
                        self.mark_dirty(cx);
                    }
                }
            }
            "delete" => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                if start < end {
                    let caret = self.document.delete_doc_range(start, end);
                    self.set_caret(caret);
                    self.mark_dirty(cx);
                } else if start.offset < cur_text.len() {
                    let next = next_char_boundary(&cur_text, start.offset);
                    let block_id = self.document.blocks[start.block_idx].id;
                    if let Ok(caret) = self.document.replace_range(block_id, start.offset..next, "") {
                        self.set_caret(DocPos {
                            block_idx: start.block_idx,
                            offset: caret,
                        });
                        self.mark_dirty(cx);
                    }
                } else if start.block_idx + 1 < self.document.blocks.len() {
                    let next_id = self.document.blocks[start.block_idx + 1].id;
                    if let Ok(Some((_, join_off))) = self.document.merge_with_previous(next_id) {
                        self.set_caret(DocPos {
                            block_idx: start.block_idx,
                            offset: join_off,
                        });
                        self.mark_dirty(cx);
                    }
                }
            }
            "tab" if is_code => {
                cx.stop_propagation();
                self.history.record(self.document.clone());
                let pos = if start < end {
                    self.document.delete_doc_range(start, end)
                } else {
                    start
                };
                let block_id = self.document.blocks[pos.block_idx].id;
                if let Ok(caret) =
                    self.document.replace_range(block_id, pos.offset..pos.offset, "    ")
                {
                    self.set_caret(DocPos {
                        block_idx: pos.block_idx,
                        offset: caret,
                    });
                    self.mark_dirty(cx);
                }
            }
            _ => {}
        }
    }

    fn toggle_format_on_active(
        &mut self,
        flag: FormatFlag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.ordered_selection();
        self.history.record(self.document.clone());
        self.document.toggle_format_doc_range(start, end, flag);
        window.focus(&self.doc_focus, cx);
        self.mark_dirty(cx);
    }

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

    fn cut_selection(&mut self, cx: &mut Context<Self>) {
        let (start, end) = self.ordered_selection();
        if start == end {
            return;
        }
        self.copy_selection(cx);
        self.history.record(self.document.clone());
        let caret = self.document.delete_doc_range(start, end);
        self.set_caret(caret);
        self.mark_dirty(cx);
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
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

        let normalized = pasted.replace("\r\n", "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                let block_id = self.document.blocks[pos.block_idx].id;
                if self.document.split_block_at(block_id, pos.offset).is_ok() {
                    pos = DocPos {
                        block_idx: pos.block_idx + 1,
                        offset: 0,
                    };
                }
            }
            let block_id = self.document.blocks[pos.block_idx].id;
            if let Ok(caret) = self.document.replace_range(block_id, pos.offset..pos.offset, line) {
                pos.offset = caret;
            }
        }
        self.set_caret(pos);
        self.mark_dirty(cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.history.undo(self.document.clone()) {
            self.document = prev;
            self.clamp_selection();
            self.mark_dirty(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.history.redo(self.document.clone()) {
            self.document = next;
            self.clamp_selection();
            self.mark_dirty(cx);
        }
    }

    fn insert_code_block_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        if self
            .document
            .push_code_block("rust", "// code block", true)
            .is_ok()
        {
            let idx = self.document.blocks.len() - 1;
            self.set_caret(DocPos {
                block_idx: idx,
                offset: 13,
            });
            window.focus(&self.doc_focus, cx);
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
        let (start, end) = self.ordered_selection();
        if !self.document.blocks.is_empty() {
            self.history.record(self.document.clone());
            let max_idx = self.document.blocks.len() - 1;
            for idx in start.block_idx.min(max_idx)..=end.block_idx.min(max_idx) {
                let block_id = self.document.blocks[idx].id;
                let _ = self.document.set_block_style(block_id, id.clone());
            }
            window.focus(&self.doc_focus, cx);
            self.mark_dirty(cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn mutate_style(
        &mut self,
        id: &StyleId,
        _window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut StyleDef),
    ) {
        self.history.record(self.document.clone());
        if let Some(def) = self.document.styles.get_mut(id) {
            f(def);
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = &self.vault else {
            return;
        };
        if let Ok(set) = vault.load_style_set(slug) {
            self.history.record(self.document.clone());
            self.document.styles = set;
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
        self.document = Document::from_template(template);
        self.set_caret(DocPos::default());
        self._band_subs.clear();
        self.band_fields =
            Self::build_band_fields(&self.document, window, cx, &mut self._band_subs);
        self.status_note = Some(format!("Loaded {} template", template.label()));
        window.focus(&self.doc_focus, cx);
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

    fn active_format(&self) -> TextFormat {
        let Some(block) = self.document.blocks.get(self.sel_head.block_idx) else {
            return TextFormat::default();
        };
        self.document.format_at(block.id, self.sel_head.offset)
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
        let text = self.active_block_text();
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
        let text = self.active_block_text();
        let (start, end) = self.ordered_selection();
        let range = if start.block_idx == end.block_idx {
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
        let text = self.active_block_text();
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.blocks.is_empty() {
            return;
        }
        let (start, end) = self.ordered_selection();
        let pos = if range_utf16.is_none() && start < end {
            self.history.record(self.document.clone());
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
        self.marked_range = None;
        if let Ok(caret) = self.document.replace_range(block_id, range, new_text) {
            self.set_caret(DocPos {
                block_idx: pos.block_idx,
                offset: caret,
            });
            self.mark_dirty(cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.blocks.is_empty() {
            return;
        }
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
        if let Ok(r_end) = self.document.replace_range(block_id, range, new_text) {
            self.marked_range = if new_text.is_empty() {
                None
            } else {
                Some(r_start..r_end)
            };
            if let Some(sel_u16) = new_selected_range_utf16 {
                let updated = self.document.blocks[pos.block_idx].plain_text();
                let rel = utf16_range_to_utf8(new_text, sel_u16);
                self.sel_anchor = DocPos {
                    block_idx: pos.block_idx,
                    offset: (r_start + rel.start).min(updated.len()),
                };
                self.sel_head = DocPos {
                    block_idx: pos.block_idx,
                    offset: (r_start + rel.end).min(updated.len()),
                };
            } else {
                self.set_caret(DocPos {
                    block_idx: pos.block_idx,
                    offset: r_end,
                });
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
        let text = self.active_block_text();
        let range = utf16_range_to_utf8(&text, range_utf16);
        Some(self.doc_layout.caret_bounds(DocPos {
            block_idx: self.sel_head.block_idx,
            offset: range.start,
        }))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let pos = self.doc_layout.pos_for_point(point);
        let text = self.document.blocks.get(pos.block_idx)?.plain_text();
        Some(utf8_offset_to_utf16(&text, pos.offset))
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
        let is_doc_focused = self.doc_focus.is_focused(window);
        let active_fmt = self.active_format();
        let (words, chars) = self.document.word_and_char_count();
        let (sel_start, sel_end) = self.ordered_selection();
        let active_style_name = self
            .document
            .styles
            .get(&self.selected_style)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Body".to_string());

        let view = cx.entity().clone();

        div()
            .size_full()
            .font_family(self.fonts.sans.clone())
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(!is_maximized, |el| {
                el.rounded(px(12.)).border_1().border_color(border)
            })
            .backdrop(bg_glass)
            .text_color(fg)
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.handle_mouse_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.is_dragging = false;
                }),
            )
            // Document-wide keyboard shortcuts
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo(cx)))
            .on_action(cx.listener(|this, _: &SaveDocument, _, cx| this.flush_save(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                if let Some(last) = this.document.blocks.last() {
                    this.sel_anchor = DocPos::default();
                    this.sel_head = DocPos {
                        block_idx: this.document.blocks.len() - 1,
                        offset: last.plain_text().len(),
                    };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &CutSelection, _, cx| this.cut_selection(cx)))
            .on_action(cx.listener(|this, _: &PasteClipboard, _, cx| this.paste_clipboard(cx)))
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
            // Unified top bar (44px): draggable title, actions, Format toggle, window controls
            .child(
                div()
                    .h(px(44.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .backdrop(container_glass)
                    .border_b_1()
                    .border_color(border)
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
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
                    .child(div().w(px(1.)).h(px(18.)).bg(border))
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
            // Compact Google Docs / Pages formatting bar (34px)
            .child(
                div()
                    .h(px(34.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .backdrop(container_glass)
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("fmt-undo")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Undo")
                                    .child("↶")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.undo(cx);
                                    })),
                            )
                            .child(
                                Button::new("fmt-redo")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Redo")
                                    .child("↷")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.redo(cx);
                                    })),
                            )
                            .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(border))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(primary.opacity(0.14))
                                    .text_xs()
                                    .font_weight(GpuiFontWeight::MEDIUM)
                                    .text_color(primary)
                                    .child(active_style_name),
                            )
                            .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(border))
                            .children(
                                [
                                    ("fmt-bold", "B", FormatFlag::Bold, active_fmt.bold),
                                    ("fmt-italic", "I", FormatFlag::Italic, active_fmt.italic),
                                    ("fmt-underline", "U", FormatFlag::Underline, active_fmt.underline),
                                    ("fmt-strike", "S", FormatFlag::Strikethrough, active_fmt.strikethrough),
                                    ("fmt-code", "</>", FormatFlag::InlineCode, active_fmt.inline_code),
                                ]
                                .into_iter()
                                .map(|(id, label, flag, active)| {
                                    Button::new(id)
                                        .size(ControlSize::Small)
                                        .variant(if active {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Ghost
                                        })
                                        .accessibility_label(format!("Toggle {flag:?}"))
                                        .child(label)
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.toggle_format_on_active(flag, window, cx);
                                            },
                                        ))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(format!("{words} words · {chars} chars")),
                    ),
            )
            // Main split: continuous paginated paper sheet + collapsible Format Inspector
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .flex()
                    .flex_row()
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
                                                    .rounded(px(2.))
                                                    .bg(rgb(0xffffff))
                                                    .shadow_md()
                                                    .border_1()
                                                    .border_color(border)
                                                    .px(px(64.))
                                                    .py(px(44.))
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .gap(px(20.))
                                                    // 3-column Header (Apple Pages style)
                                                    .child(render_three_column_band(
                                                        &self.band_fields[0..3],
                                                        border,
                                                        true,
                                                    ))
                                                    // ONE continuous, borderless Word-processor canvas (owns doc_focus inside ScrollView)
                                                    .child(
                                                        div()
                                                            .id("paper-body")
                                                            .key_context("Editor")
                                                            .track_focus(&self.doc_focus)
                                                            .flex_1()
                                                            .w_full()
                                                            .cursor_text()
                                                            .on_key_down(cx.listener(
                                                                |this,
                                                                 event: &KeyDownEvent,
                                                                 window,
                                                                 cx| {
                                                                    this.handle_key_down(
                                                                        event, window, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(
                                                                    |this,
                                                                     event: &MouseDownEvent,
                                                                     window,
                                                                     cx| {
                                                                        this.handle_canvas_mouse_down(
                                                                            event, window, cx,
                                                                        );
                                                                    },
                                                                ),
                                                            )
                                                            .child(DocumentCanvas {
                                                                shell: view.clone(),
                                                                focus_handle: self.doc_focus.clone(),
                                                                document: self.document.clone(),
                                                                fonts: self.fonts.clone(),
                                                                is_focused: is_doc_focused
                                                                    && self.caret_visible,
                                                                sel_start,
                                                                sel_end,
                                                                selection_color: primary
                                                                    .opacity(0.24),
                                                                caret_color: primary,
                                                            }),
                                                    )
                                                    // 3-column Footer (Apple Pages style)
                                                    .child(render_three_column_band(
                                                        &self.band_fields[3..6],
                                                        border,
                                                        false,
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    .when(self.inspector_open, |row| {
                        row.child(
                            div()
                                .w(px(264.))
                                .min_h(px(0.))
                                .overflow_hidden()
                                .backdrop(container_glass)
                                .border_l_1()
                                .border_color(border)
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .p(px(10.))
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
                                                .child(div().p(px(10.)).child(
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
        row.border_b_1().border_color(border.opacity(0.6))
    } else {
        row.border_t_1().border_color(border.opacity(0.6))
    }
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

/// Initializes Parallax widgets, cross-platform keybindings, and `everyword`'s unified theme.
pub fn launch(cx: &mut App) {
    parallax::widgets::init(cx);

    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
        KeyBinding::new("cmd-y", Redo, None),
        KeyBinding::new("cmd-s", SaveDocument, None),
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
