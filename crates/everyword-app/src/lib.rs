//! `everyword` application shell built the Parallax 0.6 way with a custom GPUI rich-text editor.
//!
//! Features:
//! - Custom `RichBlockElement` + `EntityInputHandler` with true mixed inline runs (**bold**,
//!   *italic*, <u>underline</u>, <s>strikethrough</s>, `inline code`) inside the same paragraph
//! - Click-to-place caret, drag-to-select, double-click word selection, full keyboard + IME
//! - Wrapped multi-line paragraphs, Enter split/flow (`Question` -> `Answer`), Shift+Enter soft break,
//!   Backspace merge at column 0, Up/Down/Left/Right cross-block navigation, Undo/Redo, Copy/Cut/Paste
//! - Unified frosted-glass top bar, compact formatting bar, scrollable canvas, and Apple Pages Inspector.

mod editor;
mod inspector;
mod theme;

use std::collections::BTreeMap;
use std::ops::Range;

use everyword_core::{
    Block, BlockId, BlockKind, Document, EditHistory, FormatFlag, StyleDef, StyleId, TemplateKind,
    TextFormat,
};
use everyword_store::{SaveEvent, SaveState, Vault, transition_save_state};
use parallax::gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight as GpuiFontWeight, Hsla, KeyBinding, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, SharedString,
    Subscription, TitlebarOptions, UTF16Selection, Window, WindowBackgroundAppearance,
    WindowBounds, WindowControlArea, WindowDecorations, WindowOptions, div, prelude::*, px, rgb,
    size, transparent_black,
};
use parallax::widgets::text_field::{TextField, TextFieldEvent, TextFieldPart};
use parallax::widgets::{
    Appearance, Button, ButtonVariant, ControlSize, Root, ScrollView, Scrollbars, SegmentItem,
    SegmentedControl, Theme,
};

use crate::editor::{BlockLayout, RichBlockElement, word_range_at};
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
    history: EditHistory,
    pub(crate) save_state: SaveState,
    inspector_tab: InspectorTab,
    inspector_open: bool,
    pub(crate) selected_style: StyleId,
    selected_block: Option<BlockId>,
    /// Selection anchor & head (UTF-8 byte offsets within `selected_block`).
    sel_anchor: usize,
    sel_head: usize,
    marked_range: Option<Range<usize>>,
    is_dragging: bool,
    doc_focus: FocusHandle,
    pub(crate) block_layouts: BTreeMap<BlockId, BlockLayout>,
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
        let document = Document::sample_assignment();
        let selected_block = document.blocks.get(1).map(|b| b.id);
        let initial_len = document
            .blocks
            .get(1)
            .map(|b| b.plain_text().len())
            .unwrap_or(0);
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

        Self {
            document,
            history: EditHistory::new(100),
            save_state: SaveState::Saved { revision: 1 },
            inspector_tab: InspectorTab::Styles,
            inspector_open: true,
            selected_style: StyleId::new("question"),
            selected_block,
            sel_anchor: initial_len,
            sel_head: initial_len,
            marked_range: None,
            is_dragging: false,
            doc_focus,
            block_layouts: BTreeMap::new(),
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

    fn selected_range(&self) -> Range<usize> {
        self.sel_anchor.min(self.sel_head)..self.sel_anchor.max(self.sel_head)
    }

    fn active_block_text(&self) -> String {
        self.selected_block
            .and_then(|id| self.document.blocks.iter().find(|b| b.id == id))
            .map(Block::plain_text)
            .unwrap_or_default()
    }

    fn clamp_caret(&mut self) {
        let len = self.active_block_text().len();
        self.sel_anchor = self.sel_anchor.min(len);
        self.sel_head = self.sel_head.min(len);
    }

    fn set_caret(&mut self, offset: usize) {
        self.sel_anchor = offset;
        self.sel_head = offset;
        self.marked_range = None;
    }

    fn handle_block_mouse_down(
        &mut self,
        block_id: BlockId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.doc_focus, cx);
        let Some(block) = self.document.blocks.iter().find(|b| b.id == block_id) else {
            return;
        };
        let text = block.plain_text();
        let style = block.style.clone();
        let offset = self
            .block_layouts
            .get(&block_id)
            .map(|l| l.index_for_position(event.position))
            .unwrap_or(text.len());

        self.selected_block = Some(block_id);
        self.selected_style = style;
        self.marked_range = None;

        if event.click_count >= 3 {
            self.sel_anchor = 0;
            self.sel_head = text.len();
            self.is_dragging = false;
        } else if event.click_count == 2 {
            let range = word_range_at(&text, offset);
            self.sel_anchor = range.start;
            self.sel_head = range.end;
            self.is_dragging = false;
        } else if event.modifiers.shift {
            self.sel_head = offset;
            self.is_dragging = true;
        } else {
            self.sel_anchor = offset;
            self.sel_head = offset;
            self.is_dragging = true;
        }
        cx.notify();
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.is_dragging {
            return;
        }
        let Some(block_id) = self.selected_block else {
            return;
        };
        if let Some(layout) = self.block_layouts.get(&block_id) {
            self.sel_head = layout.index_for_position(event.position);
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
            return;
        }
        let Some(block_id) = self.selected_block else {
            return;
        };
        let text = self.active_block_text();
        let shift = event.keystroke.modifiers.shift;
        let is_code = self
            .document
            .blocks
            .iter()
            .find(|b| b.id == block_id)
            .is_some_and(|b| matches!(b.kind, BlockKind::Code(_)));

        match event.keystroke.key.as_str() {
            "left" => {
                let range = self.selected_range();
                if !shift && range.start < range.end {
                    self.set_caret(range.start);
                } else if self.sel_head > 0 {
                    let prev = prev_char_boundary(&text, self.sel_head);
                    if shift {
                        self.sel_head = prev;
                    } else {
                        self.set_caret(prev);
                    }
                } else if !shift {
                    self.move_to_adjacent_block(block_id, -1);
                }
                cx.notify();
            }
            "right" => {
                let range = self.selected_range();
                if !shift && range.start < range.end {
                    self.set_caret(range.end);
                } else if self.sel_head < text.len() {
                    let next = next_char_boundary(&text, self.sel_head);
                    if shift {
                        self.sel_head = next;
                    } else {
                        self.set_caret(next);
                    }
                } else if !shift {
                    self.move_to_adjacent_block(block_id, 1);
                }
                cx.notify();
            }
            "home" => {
                if shift {
                    self.sel_head = 0;
                } else {
                    self.set_caret(0);
                }
                cx.notify();
            }
            "end" => {
                if shift {
                    self.sel_head = text.len();
                } else {
                    self.set_caret(text.len());
                }
                cx.notify();
            }
            "up" => {
                self.move_vertical(block_id, -1, shift);
                cx.notify();
            }
            "down" => {
                self.move_vertical(block_id, 1, shift);
                cx.notify();
            }
            "enter" => {
                self.history.record(self.document.clone());
                let range = self.selected_range();
                if shift || is_code {
                    if let Ok(caret) = self.document.replace_range(block_id, range, "\n") {
                        self.set_caret(caret);
                        self.mark_dirty(cx);
                    }
                } else {
                    if range.start < range.end {
                        let _ = self.document.replace_range(block_id, range.clone(), "");
                    }
                    if let Ok(new_id) = self.document.split_block_at(block_id, range.start) {
                        self.selected_block = Some(new_id);
                        if let Some(b) = self.document.blocks.iter().find(|b| b.id == new_id) {
                            self.selected_style = b.style.clone();
                        }
                        self.set_caret(0);
                        self.mark_dirty(cx);
                    }
                }
            }
            "backspace" => {
                let range = self.selected_range();
                self.history.record(self.document.clone());
                if range.start < range.end {
                    if let Ok(caret) = self.document.replace_range(block_id, range, "") {
                        self.set_caret(caret);
                        self.mark_dirty(cx);
                    }
                } else if range.start > 0 {
                    let prev = prev_char_boundary(&text, range.start);
                    if let Ok(caret) = self.document.replace_range(block_id, prev..range.start, "") {
                        self.set_caret(caret);
                        self.mark_dirty(cx);
                    }
                } else if let Ok(Some((prev_id, join_offset))) =
                    self.document.merge_with_previous(block_id)
                {
                    self.selected_block = Some(prev_id);
                    if let Some(b) = self.document.blocks.iter().find(|b| b.id == prev_id) {
                        self.selected_style = b.style.clone();
                    }
                    self.set_caret(join_offset);
                    self.mark_dirty(cx);
                }
            }
            "delete" => {
                let range = self.selected_range();
                self.history.record(self.document.clone());
                if range.start < range.end {
                    if let Ok(caret) = self.document.replace_range(block_id, range, "") {
                        self.set_caret(caret);
                        self.mark_dirty(cx);
                    }
                } else if range.end < text.len() {
                    let next = next_char_boundary(&text, range.end);
                    if let Ok(caret) = self.document.replace_range(block_id, range.end..next, "") {
                        self.set_caret(caret);
                        self.mark_dirty(cx);
                    }
                }
            }
            "tab" if is_code => {
                self.history.record(self.document.clone());
                let range = self.selected_range();
                if let Ok(caret) = self.document.replace_range(block_id, range, "    ") {
                    self.set_caret(caret);
                    self.mark_dirty(cx);
                }
            }
            _ => {}
        }
    }

    fn move_vertical(&mut self, block_id: BlockId, delta: isize, shift: bool) {
        let Some(layout) = self.block_layouts.get(&block_id).cloned() else {
            self.move_to_adjacent_block(block_id, delta);
            return;
        };
        let cur_pos = layout.caret_position(self.sel_head);
        let target_y = if delta < 0 {
            cur_pos.y - layout.line_height
        } else {
            cur_pos.y + layout.line_height
        };
        let top = layout.bounds.origin.y;
        let bottom = top + layout.bounds.size.height;

        if target_y < top || target_y >= bottom {
            if !shift {
                self.move_to_adjacent_block(block_id, delta);
            }
            return;
        }
        let next_idx = layout.index_for_position(Point::new(cur_pos.x, target_y));
        if shift {
            self.sel_head = next_idx;
        } else {
            self.set_caret(next_idx);
        }
    }

    fn move_to_adjacent_block(&mut self, block_id: BlockId, delta: isize) {
        let Some(idx) = self.document.blocks.iter().position(|b| b.id == block_id) else {
            return;
        };
        let Some(next_idx) = idx.checked_add_signed(delta) else {
            return;
        };
        let Some(target) = self.document.blocks.get(next_idx) else {
            return;
        };
        self.selected_block = Some(target.id);
        self.selected_style = target.style.clone();
        let caret = if delta < 0 {
            target.plain_text().len()
        } else {
            0
        };
        self.set_caret(caret);
    }

    fn toggle_format_on_active(&mut self, flag: FormatFlag, cx: &mut Context<Self>) {
        let Some(block_id) = self.selected_block else {
            return;
        };
        let range = self.selected_range();
        self.history.record(self.document.clone());
        if self
            .document
            .toggle_inline_format(block_id, range, flag)
            .is_ok()
        {
            self.mark_dirty(cx);
        }
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        let range = self.selected_range();
        if range.start >= range.end {
            return;
        }
        let text = self.active_block_text();
        if let Some(slice) = text.get(range) {
            cx.write_to_clipboard(ClipboardItem::new_string(slice.to_string()));
        }
    }

    fn cut_selection(&mut self, cx: &mut Context<Self>) {
        let Some(block_id) = self.selected_block else {
            return;
        };
        let range = self.selected_range();
        if range.start >= range.end {
            return;
        }
        self.copy_selection(cx);
        self.history.record(self.document.clone());
        if let Ok(caret) = self.document.replace_range(block_id, range, "") {
            self.set_caret(caret);
            self.mark_dirty(cx);
        }
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(block_id) = self.selected_block else {
            return;
        };
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        self.history.record(self.document.clone());
        let range = self.selected_range();
        if let Ok(caret) = self.document.replace_range(block_id, range, &text) {
            self.set_caret(caret);
            self.mark_dirty(cx);
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.history.undo(self.document.clone()) {
            self.document = prev;
            self.clamp_caret();
            self.mark_dirty(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.history.redo(self.document.clone()) {
            self.document = next;
            self.clamp_caret();
            self.mark_dirty(cx);
        }
    }

    fn insert_next_block_and_focus(
        &mut self,
        after_id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history.record(self.document.clone());
        if let Ok(new_id) = self.document.insert_next_block_after(after_id)
            && let Some(new_block) = self.document.blocks.iter().find(|b| b.id == new_id)
        {
            self.selected_block = Some(new_id);
            self.selected_style = new_block.style.clone();
            self.set_caret(0);
            window.focus(&self.doc_focus, cx);
            self.mark_dirty(cx);
        }
    }

    fn insert_code_block_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.record(self.document.clone());
        if let Ok(new_id) = self
            .document
            .push_code_block("rust", "// new code block", true)
        {
            self.selected_block = Some(new_id);
            self.selected_style = StyleId::new("code");
            self.set_caret(17);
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_style = id.clone();
        if let Some(block_id) = self.selected_block {
            self.history.record(self.document.clone());
            let _ = self.document.set_block_style(block_id, id);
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
        self.selected_block = self.document.blocks.first().map(|b| b.id);
        self.selected_style = self
            .document
            .blocks
            .first()
            .map(|b| b.style.clone())
            .unwrap_or_else(|| StyleId::new("body"));
        self.set_caret(0);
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
        let Some(block_id) = self.selected_block else {
            return TextFormat::default();
        };
        self.document.format_at(block_id, self.sel_head)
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
        let range = self.selected_range();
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
        let Some(block_id) = self.selected_block else {
            return;
        };
        let text = self.active_block_text();
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&text, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range());
        self.marked_range = None;
        if let Ok(caret) = self.document.replace_range(block_id, range, new_text) {
            self.set_caret(caret);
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
        let Some(block_id) = self.selected_block else {
            return;
        };
        let text = self.active_block_text();
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&text, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range());
        let start = range.start;
        if let Ok(end) = self.document.replace_range(block_id, range, new_text) {
            self.marked_range = if new_text.is_empty() {
                None
            } else {
                Some(start..end)
            };
            if let Some(sel_u16) = new_selected_range_utf16 {
                let updated = self.active_block_text();
                let rel = utf16_range_to_utf8(new_text, sel_u16);
                let a = (start + rel.start).min(updated.len());
                let b = (start + rel.end).min(updated.len());
                self.sel_anchor = a;
                self.sel_head = b;
            } else {
                self.set_caret(end);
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
        let block_id = self.selected_block?;
        let layout = self.block_layouts.get(&block_id)?;
        let text = self.active_block_text();
        let range = utf16_range_to_utf8(&text, range_utf16);
        Some(layout.caret_bounds(range.start))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let block_id = self.selected_block?;
        let layout = self.block_layouts.get(&block_id)?;
        let text = self.active_block_text();
        let utf8_idx = layout.index_for_position(point);
        Some(utf8_offset_to_utf16(&text, utf8_idx))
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
        let active_style_name = self
            .document
            .styles
            .get(&self.selected_style)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Body".to_string());

        let prefixes = self.document.resolved_prefixes();
        let view = cx.entity().clone();
        let fallback_style = self
            .document
            .styles
            .get(&StyleId::new("body"))
            .cloned()
            .unwrap_or_else(|| {
                everyword_core::StyleSet::default_presets()
                    .iter()
                    .next()
                    .cloned()
                    .unwrap_or(StyleDef {
                        id: StyleId::new("body"),
                        name: "Body".to_string(),
                        built_in: true,
                        font_family: "System".to_string(),
                        font_size_pt: 11.5,
                        font_weight: everyword_core::FontWeight::Regular,
                        line_height: 1.5,
                        space_before_pt: 0.0,
                        space_after_pt: 8.0,
                        text_rgb: 0x1f2937,
                        align: everyword_core::TextAlign::Left,
                        next_style: None,
                        numbering: None,
                        decoration: Default::default(),
                    })
            });

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .track_focus(&self.doc_focus)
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
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_down(event, window, cx);
            }))
            // Document-wide keyboard shortcuts
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo(cx)))
            .on_action(cx.listener(|this, _: &SaveDocument, _, cx| this.flush_save(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                let len = this.active_block_text().len();
                this.sel_anchor = 0;
                this.sel_head = len;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &CutSelection, _, cx| this.cut_selection(cx)))
            .on_action(cx.listener(|this, _: &PasteClipboard, _, cx| this.paste_clipboard(cx)))
            .on_action(cx.listener(|this, _: &ToggleBold, _, cx| {
                this.toggle_format_on_active(FormatFlag::Bold, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleItalic, _, cx| {
                this.toggle_format_on_active(FormatFlag::Italic, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleUnderline, _, cx| {
                this.toggle_format_on_active(FormatFlag::Underline, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleStrikethrough, _, cx| {
                this.toggle_format_on_active(FormatFlag::Strikethrough, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleInlineCode, _, cx| {
                this.toggle_format_on_active(FormatFlag::InlineCode, cx)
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
            // Compact Google Docs / Pages-style inline formatting bar (34px)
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
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.toggle_format_on_active(flag, cx);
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
            // Main split: scrollable paginated canvas + collapsible Format Inspector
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
                                                    .rounded(px(3.))
                                                    .bg(rgb(0xffffff))
                                                    .shadow_md()
                                                    .border_1()
                                                    .border_color(border)
                                                    .px(px(56.))
                                                    .py(px(40.))
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .gap(px(20.))
                                                    .child(render_three_column_band(
                                                        &self.band_fields[0..3],
                                                        border,
                                                        true,
                                                    ))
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
                                                                        let block_id = block.id;
                                                                        let style = self
                                                                            .document
                                                                            .styles
                                                                            .get(&block.style)
                                                                            .cloned()
                                                                            .unwrap_or_else(|| {
                                                                                fallback_style.clone()
                                                                            });
                                                                        let is_active = self
                                                                            .selected_block
                                                                            == Some(block_id);
                                                                        let sel = self.selected_range();
                                                                        render_rich_block_container(
                                                                            block,
                                                                            &style,
                                                                            prefix,
                                                                            is_active,
                                                                            is_doc_focused,
                                                                            sel,
                                                                            primary,
                                                                            view.clone(),
                                                                            self.doc_focus.clone(),
                                                                        )
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "doc-block-{}",
                                                                                block_id.0
                                                                            ),
                                                                        ))
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            cx.listener(
                                                                                move |this,
                                                                                      event: &MouseDownEvent,
                                                                                      window,
                                                                                      cx| {
                                                                                    this.handle_block_mouse_down(
                                                                                        block_id,
                                                                                        event,
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ),
                                                                        )
                                                                    }),
                                                            ),
                                                    )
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
        row.border_b_1().border_color(border)
    } else {
        row.border_t_1().border_color(border)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rich_block_container(
    block: &Block,
    style: &StyleDef,
    prefix: Option<String>,
    is_active: bool,
    is_focused: bool,
    selection: Range<usize>,
    primary: Hsla,
    shell: Entity<EditorShell>,
    focus_handle: FocusHandle,
) -> parallax::gpui::Div {
    let mut container = div().w_full().flex().flex_col().rounded(px(4.)).cursor_text();

    if let Some(bg) = style.decoration.background_rgb {
        container = container.bg(rgb(bg));
    }
    if style.decoration.padding_pt > 0.0 {
        container = container.p(px(style.decoration.padding_pt));
    }
    if let Some(accent) = style.decoration.left_accent_rgb {
        container = container
            .border_l(px(style.decoration.left_accent_pt))
            .border_color(rgb(accent));
    } else if let Some(border_rgb) = style.decoration.border_rgb {
        container = container
            .border(px(style.decoration.border_pt))
            .border_color(rgb(border_rgb));
    }

    if is_active {
        container = container.border_1().border_color(primary.opacity(0.35));
    }

    match &block.kind {
        BlockKind::Paragraph { .. } => container.child(RichBlockElement {
            shell,
            focus_handle,
            block: block.clone(),
            style: style.clone(),
            prefix,
            is_active,
            is_focused,
            selection,
            selection_color: primary.opacity(0.24),
            caret_color: primary,
        }),
        BlockKind::Code(code) => container
            .gap(px(4.))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x6b7280))
                    .child(code.language.clone()),
            )
            .child(RichBlockElement {
                shell,
                focus_handle,
                block: block.clone(),
                style: style.clone(),
                prefix: None,
                is_active,
                is_focused,
                selection,
                selection_color: primary.opacity(0.24),
                caret_color: primary,
            }),
        BlockKind::Image(img) => container.child(format!(
            "[Image: {} ({:.0}x{:.0} pt)]",
            img.alt_text, img.display_width_pt, img.display_height_pt
        )),
        BlockKind::Divider => container.h(px(1.)).bg(rgb(0xd1d5db)),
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
