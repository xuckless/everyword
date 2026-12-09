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
    cx.new(|cx| {
        TextField::new(id, cx)
            .placeholder(placeholder)
            .part(TextFieldPart::Field, |s| {
                s.bg(rgb(ChromeColors::CONTROL_BG))
                    .rounded(px(Grid::CONTROL_RADIUS))
                    .px(px(8.))
                    .h(px(Grid::CONTROL_H))
            })
            .part(TextFieldPart::Input, |s| {
                s.text_size(px(13.)).text_color(rgb(ChromeColors::FOREGROUND))
            })
    })
}

impl EditorShell {
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Seed the query from a selection inside one text unit, as Pages does.
        let (start, end) = self.ordered_selection();
        let seed = (start < end && (start.block_idx, start.cell_idx) == (end.block_idx, end.cell_idx))
            .then(|| self.document.extract_doc_range(start, end))
            .filter(|text| !text.contains('\n'));
        if let Some(seed) = seed {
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
        self.status_note = Some(match count {
            1 => "Replaced 1 match".to_string(),
            n => format!("Replaced {n} matches"),
        });
        self.clamp_selection(window, cx);
        self.refresh_find();
        cx.notify();
    }

    pub(crate) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let FindState::Open { matches, current } = &self.find else {
            return None;
        };
        let muted: Hsla = rgb(ChromeColors::MUTED_FG).into();
        let fg: Hsla = rgb(ChromeColors::FOREGROUND).into();
        let count = match (current, matches.len()) {
            (_, 0) if self.find_query.is_empty() => String::new(),
            (_, 0) => "No matches".to_string(),
            (Some(i), n) => format!("{} of {n}", i + 1),
            (None, n) => format!("{n} matches"),
        };
        // Glyph buttons are square; worded buttons size to their label.
        let small_button = |id: &'static str, label: &'static str, a11y: &'static str| {
            Button::new(id)
                .h(px(Grid::CONTROL_H))
                .when(label.chars().count() <= 2, |b| b.w(px(Grid::CONTROL_H)))
                .px(px(6.))
                .variant(ButtonVariant::Secondary)
                .accessibility_label(a11y)
                .child(div().text_size(px(12.)).text_color(fg).child(label))
        };
        let toggles = OPTION_TOGGLES.iter().map(|toggle| {
            let mut options = self.find_options;
            let on = *(toggle.flag)(&mut options);
            let flag = toggle.flag;
            small_button(toggle.id, toggle.glyph, toggle.label)
                .variant(if on { ButtonVariant::Primary } else { ButtonVariant::Secondary })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let flag = flag(&mut this.find_options);
                    *flag = !*flag;
                    this.refresh_find();
                    this.select_current_match(window, cx);
                }))
        });
        let field_row = |field: &Entity<TextField>| div().flex_1().min_w(px(160.)).child(field.clone());
        Some(
            apply_frost_glass(continuous(div(), Grid::MENU_RADIUS), cx, 24.0, 0.35)
                .id("find-bar")
                .w(px(480.))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .border_1()
                .border_color(rgb(ChromeColors::BORDER))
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
                        .gap(px(4.))
                        .child(field_row(&self.find_field))
                        .child(div().flex_shrink_0().text_size(px(12.)).text_color(muted).child(count))
                        .child(small_button("find-prev", "‹", "Previous match").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| this.step_find(false, window, cx),
                        )))
                        .child(small_button("find-next", "›", "Next match").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| this.step_find(true, window, cx),
                        )))
                        .children(toggles)
                        .child(small_button("find-close", "✕", "Close find").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| this.close_find(window, cx),
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(field_row(&self.replace_field))
                        .child(small_button("find-replace", "Replace", "Replace match").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.replace_current_match(window, cx)
                            }),
                        ))
                        .child(small_button("find-replace-all", "All", "Replace all matches").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.replace_all_matches(window, cx)
                            }),
                        )),
                ),
        )
    }
}
