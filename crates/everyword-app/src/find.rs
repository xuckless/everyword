//! Find & Replace bar (`Ctrl/⌘F`): a floating bar over the canvas that searches the document
//! through the pure `everyword_core::search` engine and highlights every match on the paper.
use super::*;
use everyword_core::{FindMatch, FindOptions, find_all, replace_all, replace_match};
use parallax::gpui::Stateful;
use parallax::gpui::Div;

/// The bar's lifecycle. While open it holds the matches of the current query in reading order and
/// which one is selected; every document change recomputes them.
#[derive(Clone, Default)]
pub(crate) enum FindState {
    #[default]
    Closed,
    Open {
        matches: Rc<[FindMatch]>,
        current: Option<usize>,
    },
}

/// One option toggle on the bar: its id, glyph, accessible label, and the option it flips.
struct OptionToggle {
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    flag: fn(&mut FindOptions) -> &mut bool,
}

/// The bar's option toggles, as data the bar renders and the engine reads.
const OPTION_TOGGLES: [OptionToggle; 2] = [
    OptionToggle { id: "find-match-case", glyph: "Aa", label: "Match case", flag: |o| &mut o.match_case },
    OptionToggle { id: "find-whole-words", glyph: "W", label: "Whole words", flag: |o| &mut o.whole_words },
];

pub(crate) fn new_field(id: &'static str, placeholder: &'static str, cx: &mut App) -> Entity<TextField> {
    // Geometry only: colours come from the per-appearance theme (`theme.styles.text_field`),
    // never captured here — a palette captured before the appearance sync drew dark-on-dark.
    cx.new(move |cx| {
        TextField::new(id, cx)
            .placeholder(placeholder)
            .part(TextFieldPart::Field, move |s| {
                // Height AND min-height at the design size: the theme's touch-scaled min_h
                // would grow the rows past the find bar's touch-scaled height budget.
                s.rounded(px(Grid::CONTROL_RADIUS))
                    .px(px(Grid::U * 2.))
                    .h(px(Grid::CONTROL_H))
                    .min_h(px(Grid::CONTROL_H))
            })
            .part(TextFieldPart::Input, move |s| s.text_size(px(Grid::TEXT_LABEL)))
    })
}

/// The find bar's width (`100u`); its height follows the touch scale (see `EditorShell::find_h`):
/// other floating glass keeps clear of it.
pub(crate) const FIND_W: f32 = Grid::U * 100.;

impl EditorShell {
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Seed the query from a selection inside one text unit, as Pages does.
        let (start, end) = self.ordered_selection();
        let seed = (start < end && (start.block_idx, start.cell_idx) == (end.block_idx, end.cell_idx))
            .then(|| self.document.extract_doc_range(start, end))
            .filter(|text| !text.contains('\n'));
        if let Some(seed) = seed {
            // `set_text` emits no `Change`, so mirror the seeded query here or the first search
            // would run the previous (often empty) query instead of the selected text.
            self.find_query.clone_from(&seed);
            self.find_field.update(cx, |f, cx| f.set_text(&seed, window, cx));
        }
        if matches!(self.find, FindState::Closed) {
            self.find = FindState::Open { matches: Rc::from([]), current: None };
        }
        self.refresh_find();
        self.select_current_match(window, cx);
        self.find_field.update(cx, |f, cx| f.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = FindState::Closed;
        window.focus(&self.doc_focus, cx);
        cx.notify();
    }

    /// Recomputes the matches of the current query; the selected match becomes the first one at or
    /// after the selection, wrapping to the first.
    pub(crate) fn refresh_find(&mut self) {
        let FindState::Open { .. } = self.find else {
            return;
        };
        let query = self.find_query.clone();
        let matches: Rc<[FindMatch]> = find_all(&self.document, &query, self.find_options).into();
        let (from, _) = self.ordered_selection();
        let current = (!matches.is_empty())
            .then(|| matches.iter().position(|m| m.start >= from).unwrap_or(0));
        self.find = FindState::Open { matches, current };
    }

    pub(crate) fn select_current_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let FindState::Open { matches, current: Some(i) } = &self.find else {
            return;
        };
        let m = matches[*i];
        self.set_caret(m.start, window, cx);
        self.sel_head = m.end;
        self.caret_reveal = CaretReveal::Pending;
        cx.notify();
    }

    pub(crate) fn step_find(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Edit ▸ Find Next/Previous with the bar closed opens it (selecting the first match)
        // instead of silently doing nothing while the menu item looks enabled.
        if matches!(self.find, FindState::Closed) {
            self.open_find(window, cx);
            return;
        }
        if let FindState::Open { matches, current: Some(i) } = &mut self.find {
            let n = matches.len();
            *i = if forward { (*i + 1) % n } else { (*i + n - 1) % n };
        }
        self.select_current_match(window, cx);
    }

    fn replacement(&self, cx: &App) -> String {
        self.replace_field.read(cx).text().to_string()
    }

    pub fn replace_current_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let FindState::Open { matches, current: Some(i) } = &self.find else {
            return;
        };
        let m = matches[*i];
        let replacement = self.replacement(cx);
        let caret = self.edit(EditGroup::Discrete, cx, |d| replace_match(d, m, &replacement));
        // The next match is the first one after the replacement.
        self.set_caret(caret, window, cx);
        self.refresh_find();
        self.select_current_match(window, cx);
    }

    pub fn replace_all_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (query, replacement, options) = (self.find_query.clone(), self.replacement(cx), self.find_options);
        let count = self.edit(EditGroup::Discrete, cx, |d| replace_all(d, &query, &replacement, options));
        self.note(
            match count {
                1 => "Replaced 1 match".to_string(),
                n => format!("Replaced {n} matches"),
            },
            cx,
        );
        self.clamp_selection(window, cx);
        self.refresh_find();
        self.select_current_match(window, cx);
        cx.notify();
    }

    /// One find-bar field row: the field (with its Cut/Copy/Paste/Select-All context menu)
    /// flexing to fill its row.
    fn field_row(&self, kind: FieldKind, field: &Entity<TextField>, cx: &mut Context<Self>) -> Div {
        div().flex_1().min_w_0().child(ui::ctx_menu(
            match kind {
                FieldKind::FindQuery => "find-query-context",
                FieldKind::FindReplace => "find-replace-context",
                FieldKind::Title => "find-context",
            },
            "Text",
            field.clone(),
            self.field_context_items(kind, field, cx),
        ))
    }

    /// The find bar's height: two control rows at the touch-scaled control height, a unit
    /// around and between them. Fixed 28px rows would spill past a fixed height on touch
    /// devices, where the bar's buttons scale up but the fields stay design-sized.
    pub(crate) fn find_h(&self) -> f32 {
        Grid::CONTROL_H * self.touch_scale * 2. + Grid::U * 3.
    }

    /// Find and replace, on floating glass under the bar.
    pub(crate) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let FindState::Open { matches, current } = &self.find else {
            return None;
        };
        let count = match (current, matches.len()) {
            (_, 0) if self.find_query.is_empty() => String::new(),
            (_, 0) => "No matches".to_string(),
            (Some(i), n) => format!("{} of {n}", i + 1),
            (None, n) => format!("{n} matches"),
        };
        // Collected eagerly: the lazy iterator would hold its `cx` borrow across the field rows.
        let toggles: Vec<_> = OPTION_TOGGLES.iter().map(|toggle| {
            let mut options = self.find_options;
            let on = *(toggle.flag)(&mut options);
            let flag = toggle.flag;
            Btn::new(toggle.id, Kind::Well)
                .content(div().text_size(px(Grid::TEXT_SMALL)).child(toggle.glyph))
                .title(toggle.label)
                .on(on)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let flag = flag(&mut this.find_options);
                    *flag = !*flag;
                    this.refresh_find();
                    this.select_current_match(window, cx);
                }))
        }).collect();
        // (fields are built by `field_row` below, which carries each field's context menu)
        // Never wider than the free desk between the panels: on a phone the full bar would run
        // off the edge, and at medium widths it would slide under the navigator/inspector.
        let free_w = self.free_desk_w(self.viewport_w);
        let bar_w = if free_w > 0. { FIND_W.min((free_w - Grid::FLOAT_GAP * 2.).max(Grid::U * 20.)) } else { FIND_W };
        Some(
            float_glass(div(), cx, Grid::MENU_RADIUS)
                .block_mouse_except_scroll()
                .id("find-bar")
                .aria_label("Find and replace")
                .w(px(bar_w))
                .h(px(self.find_h()))
                .p(px(Grid::U))
                .flex()
                .flex_col()
                .gap(px(Grid::U))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_find(window, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(self.field_row(FieldKind::FindQuery, &self.find_field, cx))
                        .child(
                            div()
                                .flex_none()
                                .px(px(Grid::U * 2.))
                                .text_size(px(Grid::TEXT_SMALL))
                                .text_color(palette(cx).ink2_h())
                                .child(count),
                        )
                        .child(Btn::new("find-prev", Kind::Ghost).icon(IconGlyph::Previous).title("Previous match").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.step_find(false, window, cx)),
                        ))
                        .child(Btn::new("find-next", Kind::Ghost).icon(IconGlyph::Next).title("Next match").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.step_find(true, window, cx)),
                        ))
                        .children(toggles)
                        .child(Btn::new("find-close", Kind::Ghost).icon(IconGlyph::Close).title("Close find").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.close_find(window, cx)),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(Grid::U))
                        .child(self.field_row(FieldKind::FindReplace, &self.replace_field, cx))
                        .child(Btn::new("find-replace", Kind::Well).label("Replace").title("Replace match").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.replace_current_match(window, cx)),
                        ))
                        .child(Btn::new("find-replace-all", Kind::Well).label("All").title("Replace all matches").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.replace_all_matches(window, cx)),
                        )),
                ),
        )
    }
}
