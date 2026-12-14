//! The design's widget types (`ui.tsx`), the vocabulary every surface is built from: a feature the
//! design does not draw still uses these. Each is a Parallax widget restyled by the theme (`theme.rs`),
//! except the slider, which the design draws in ink rather than the primary violet.
//!
//! - [`Btn`]: `primary`, `well` or `ghost`; bar (32px) or control (28px) size; `on`; icon and label.
//! - [`Seg`]: a segmented control whose thumb slides and stretches.
//! - [`select`], [`stepper`], [`toggle`]: the themed select, spin button and generic switch.
//! - [`Slider`]: follows the pointer 1:1 while held; its knob stretches as it travels.
//! - [`Swatches`], [`Tile`], [`FitStatus`]: colour wells, figure tiles, the fit check's dot and words.
//! - [`row`], [`col`], [`cols`], [`group`], [`pair`], [`section`], [`swap`]: the inspector's layout.

use std::rc::Rc;

use parallax::gpui::{
    AnyElement, App, Bounds, ClipboardItem, ClickEvent, Div, ElementId, Hsla, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderOnce, Role, SharedString,
    Stateful, TouchEvent, TouchPhase, Window, canvas, div, point, prelude::*, px, rgb,
};
use parallax::motion::Presence;
use parallax::widgets::{
    Button, ButtonGroup, ButtonGroupKind, ButtonGroupSelection, ButtonVariant, ContextMenu, ControlSize,
    MenuBuilder as _, MenuItem, PreviewOn, SegmentItem, SegmentedControl, SegmentedPart, Select, SelectState,
    SpinButton, SpinButtonState, generic,
};

use crate::icons::{IconGlyph, glyph};
use parallax_style::transition::{Props, TransitionExt as _, Transitioned};

use crate::motion::{EASE_OUT, HOVER_MS, OPEN_MS, KNOB_STRETCH, PRESS_SCALE, hover, overlap_in, overlap_out, press, timing};
use crate::theme::{Grid, Veil, palette};

type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
/// A callback that receives the value a control was set to.
type OnValue<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// `Btn`'s `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Well,
    Ghost,
}

/// A control's size: the inspector's and floating glass's 28px, or the bar's 32px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Control,
    Bar,
}

impl Size {
    pub const fn height(self) -> f32 {
        match self {
            Self::Control => Grid::CONTROL_H,
            Self::Bar => Grid::CONTROL_BAR_H,
        }
    }

    const fn control(self) -> ControlSize {
        match self {
            Self::Control => ControlSize::Small,
            Self::Bar => ControlSize::Medium,
        }
    }
}

/// `ui.tsx`'s `Btn`: icon and/or label, square when it has no label, `on` when it stands for a state
/// that is on. Scales to 0.97 while pressed.
#[derive(IntoElement)]
pub struct Btn {
    id: SharedString,
    kind: Kind,
    size: Size,
    icon: Option<IconGlyph>,
    label: Option<SharedString>,
    content: Option<AnyElement>,
    title: Option<SharedString>,
    on: bool,
    disabled: bool,
    wide: bool,
    on_click: Option<Handler>,
}

impl Btn {
    pub fn new(id: impl Into<SharedString>, kind: Kind) -> Self {
        Self {
            id: id.into(),
            kind,
            size: Size::Control,
            icon: None,
            label: None,
            content: None,
            title: None,
            on: false,
            disabled: false,
            wide: false,
            on_click: None,
        }
    }

    pub fn bar(mut self) -> Self {
        self.size = Size::Bar;
        self
    }

    pub fn icon(mut self, icon: IconGlyph) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Drawn in place of a label: a glyph in the document's own type, such as the italic `I`.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// The accessible name (and the label's, when the button shows none).
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl Btn {
    /// The configured Parallax button, without the press scale: a menu's trigger.
    pub fn into_button(self) -> Button {
        let square = self.label.is_none() && self.content.is_none();
        let name = self.title.clone().or_else(|| self.label.clone()).unwrap_or_default();
        let variant = match self.kind {
            Kind::Primary => ButtonVariant::Primary,
            Kind::Well => ButtonVariant::Secondary,
            Kind::Ghost => ButtonVariant::Ghost,
        };
        Button::new(ElementId::Name(self.id))
            .variant(variant)
            .size(self.size.control())
            .selected(self.on)
            .disabled(self.disabled)
            .accessibility_label(name)
            .when_some(self.icon, |b, g| b.icon(glyph(g)))
            .when_some(self.label, |b, label| b.label(label))
            .when_some(self.content, |b, c| b.child(c))
            .when(square, |b| b.w(px(self.size.height())).px(px(0.)))
            .when(self.wide, |b| b.w_full())
            .when_some(self.on_click, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
    }
}

impl RenderOnce for Btn {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (id, disabled, wide) = (self.id.clone(), self.disabled, self.wide);
        let button = self.into_button();
        pressable(id, disabled, button, move |d| d.when(wide, |d| d.w_full()), window, cx)
    }
}

/// `:active { scale: 0.97 }`: `child` scales while the pointer holds it, down at the press's speed
/// and back at the open's (a CSS transform: layout stays put, the hit box follows). `layout` sizes the
/// pressed box in its parent.
pub fn pressable(
    id: SharedString,
    disabled: bool,
    child: impl IntoElement + 'static,
    layout: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    window: &mut Window,
    cx: &mut App,
) -> Transitioned<Stateful<Div>> {
    let held = window.use_keyed_state(SharedString::from(format!("{id}-held")), cx, |_, _| false);
    let pressed = *held.read(cx) && !disabled;
    let touch = held.clone();
    let set = move |to: bool| {
        let held = held.clone();
        move |_: &MouseUpEvent, _: &mut Window, cx: &mut App| held.update(cx, |h, cx| {
            *h = to;
            cx.notify();
        })
    };
    let down = set(true);
    div()
        .id(SharedString::from(format!("{id}-press")))
        .flex()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, w, cx| down(&MouseUpEvent::default(), w, cx))
        .on_mouse_up(MouseButton::Left, set(false))
        .on_mouse_up_out(MouseButton::Left, set(false))
        // A finger reaches the mouse handlers only once it leaves the glass; answer it at once,
        // while it is still down (and clear on cancel, so a stolen touch never sticks pressed).
        .on_touch(move |event: &TouchEvent, _: &mut Window, cx| {
            let to = matches!(event.phase, TouchPhase::Started);
            if to || matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                touch.update(cx, |h, cx| {
                    *h = to && !disabled;
                    cx.notify();
                });
            }
        })
        .map(layout)
        .scale(if pressed { PRESS_SCALE } else { 1.0 })
        .child(child)
        .transition(Props::SCALE, press(pressed))
}

/// `:hover` as a value, so a transition can animate what it changes (GPUI's `.hover` styles apply at
/// paint and cannot): whether the pointer is over `id`, and the `on_hover` handler that keeps it.
pub fn hovered(
    id: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> (bool, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let state = window.use_keyed_state(SharedString::from(format!("{id}-hover")), cx, |_, _| false);
    let over = *state.read(cx);
    (over, move |over: &bool, _: &mut Window, cx: &mut App| {
        state.update(cx, |s, cx| {
            *s = *over;
            cx.notify();
        })
    })
}

/// `ui.tsx`'s `Seg`: one choice of a few; `None` shows no thumb. Clicking the chosen item calls
/// `on_deselect` when given (the bar's inspector switch closes the inspector that way).
pub struct Seg {
    id: SharedString,
    label: SharedString,
    items: Vec<(SharedString, Option<IconGlyph>)>,
    selected: Option<usize>,
    size: Size,
    hide_text: bool,
    on_change: Option<OnValue<usize>>,
    on_deselect: Option<OnValue<()>>,
}

impl Seg {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        items: impl IntoIterator<Item = (impl Into<SharedString>, Option<IconGlyph>)>,
        selected: Option<usize>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            items: items.into_iter().map(|(l, g)| (l.into(), g)).collect(),
            selected,
            size: Size::Control,
            hide_text: false,
            on_change: None,
            on_deselect: None,
        }
    }

    pub fn bar(mut self) -> Self {
        self.size = Size::Bar;
        self
    }

    pub fn hide_text(mut self, hide: bool) -> Self {
        self.hide_text = hide;
        self
    }

    pub fn on_change(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    pub fn on_deselect(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_deselect = Some(Rc::new(move |(), w, cx| f(w, cx)));
        self
    }

    /// The control, as wide as its items (`hug`) or as its column (`wide`).
    pub fn build(self, wide: bool) -> SegmentedControl {
        let h = self.size.height();
        let id = self.id.clone();
        let segments = self.items.into_iter().enumerate().map(|(ix, (label, icon))| {
            let chosen = self.selected == Some(ix);
            let text = (!self.hide_text).then(|| div().child(label.clone()));
            let content = div()
                .id(SharedString::from(format!("{id}-content-{ix}")))
                .flex()
                .items_center()
                .gap(px(Grid::U * 1.5))
                .children(icon.map(glyph))
                .children(text)
                .when_some(self.on_deselect.clone().filter(|_| chosen), |d, f| {
                    d.on_click(move |_, w, cx| f((), w, cx))
                });
            SegmentItem::new(label).content(content)
        });
        SegmentedControl::new(self.id)
            .segments(segments)
            .selected(self.selected)
            .accessibility_label(self.label)
            .part(SegmentedPart::Track, move |s| s.h(px(h)))
            .part(SegmentedPart::Segment, move |s| s.h(px(h - 4.)))
            .when(wide, |s| s.w_full())
            .when_some(self.on_change, |s, f| s.on_change(move |ix, w, cx| f(ix, w, cx)))
    }
}

/// Joined toggles, any number on (`on` lists them): a toolbar of toggle buttons in the `Seg`'s track,
/// each one that is on lit as its thumb, as wide as its column. `on_select` gets the flipped item.
pub fn toggles(
    id: &'static str,
    label: &'static str,
    items: impl IntoIterator<Item = SegmentItem>,
    on: Vec<usize>,
) -> ButtonGroup {
    let items: Vec<SegmentItem> = items.into_iter().collect();
    let count = u16::try_from(items.len()).unwrap_or(u16::MAX);
    ButtonGroup::new(id)
        .kind(ButtonGroupKind::Connected)
        .selection(ButtonGroupSelection::Multiple(on))
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Small)
        .accessibility_label(label)
        .items(items)
        .w_full()
        // The group keeps each item its natural width; equal columns stretch them across the row.
        .grid()
        .grid_cols(count)
}

/// `ui.tsx`'s `Select`: the themed select at the control size.
pub fn select(id: &'static str, state: &parallax::gpui::Entity<SelectState>, label: &'static str) -> Select {
    Select::new(id, state).w_full().size(ControlSize::Small).label(label).accessibility_id(id)
}

/// `ui.tsx`'s `Stepper`: − value + in one well; the value can be typed.
pub fn stepper(
    id: &'static str,
    state: &parallax::gpui::Entity<SpinButtonState>,
    label: impl Into<SharedString>,
) -> SpinButton {
    SpinButton::new(id, state).w_full().accessibility_label(label)
}

/// `ui.tsx`'s `Row` with a `Toggle`: the label left, the switch at the row's end.
pub fn toggle(
    id: impl Into<ElementId>,
    on: bool,
    label: &'static str,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> generic::Switch {
    generic::Switch::new(id, on).label(label).on_change(move |on, w, cx| on_change(*on, w, cx))
}

/// The slider's pointer, while it is held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Hold {
    #[default]
    Free,
    Held,
}

#[derive(Default)]
struct SliderState {
    bounds: Option<Bounds<Pixels>>,
    hold: Hold,
}

/// `ui.tsx`'s `Slider`: an ink fill on a veil track; the knob follows the pointer 1:1 while held and
/// stretches along its travel while it moves. Arrow keys step by 8.
#[derive(IntoElement)]
pub struct Slider {
    id: SharedString,
    value: f32,
    min: f32,
    max: f32,
    label: SharedString,
    on_change: OnValue<f32>,
}

impl Slider {
    /// `KEY_STEP`: an arrow key's step.
    const KEY_STEP: f32 = 8.0;

    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        value: f32,
        (min, max): (f32, f32),
        on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), value, min, max, label: label.into(), on_change: Rc::new(on_change) }
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| SliderState::default());
        let focus = window.use_keyed_state(SharedString::from(format!("{}-focus", self.id)), cx, |_, cx| {
            cx.focus_handle()
        });
        let focus = focus.read(cx).clone();
        let held = state.read(cx).hold == Hold::Held;
        let (min, max) = (self.min, self.max.max(self.min + 1.));
        let f = ((self.value - min) / (max - min)).clamp(0., 1.);
        let at = move |x: Pixels, b: Bounds<Pixels>| {
            (min + ((x - b.left()) / b.size.width).clamp(0., 1.) * (max - min)).round()
        };
        let knob = Grid::SLIDER_KNOB;
        let pal = palette(cx);
        let (ink, ink_2): (Hsla, Hsla) = (pal.ink_h(), pal.ink2_h());
        // A full control height of hit area (a finger needs more than the 20px rail box).
        let hit_h = Grid::CONTROL_H;
        let rail = |w: parallax::gpui::DefiniteLength, color: Hsla| {
            div()
                .absolute()
                .left_0()
                .top(px((hit_h - Grid::SLIDER_TRACK) / 2.))
                .h(px(Grid::SLIDER_TRACK))
                .w(w)
                .rounded(px(Grid::SLIDER_TRACK))
                .bg(color)
        };
        let (on_down, on_drag, on_key, on_touch_value) = (
            self.on_change.clone(),
            self.on_change.clone(),
            self.on_change.clone(),
            self.on_change,
        );
        let (down_state, paint_state, touch_state) = (state.clone(), state.clone(), state.clone());
        let value = self.value;
        let focus_down = focus.clone();
        let focus_touch = focus.clone();
        div()
            .id(self.id.clone())
            .role(Role::Slider)
            .aria_label(self.label)
            .track_focus(&focus)
            .relative()
            .h(px(hit_h))
            .mx(px(knob / 2.))
            .cursor_pointer()
            .on_key_down(move |e: &KeyDownEvent, w, cx| {
                let step = match e.keystroke.key.as_str() {
                    "left" => -Self::KEY_STEP,
                    "right" => Self::KEY_STEP,
                    _ => return,
                };
                on_key((value + step).clamp(min, max), w, cx);
            })
            .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, w, cx| {
                // A click also takes keyboard focus, so the arrow keys step the slider after it.
                w.focus(&focus_down, cx);
                let Some(b) = down_state.read(cx).bounds else { return };
                down_state.update(cx, |s, cx| {
                    s.hold = Hold::Held;
                    cx.notify();
                });
                on_down(at(e.position.x, b), w, cx);
            })
            // Touch drags the same way, phase by phase; a cancelled touch commits nothing more.
            .on_touch(move |e: &TouchEvent, w, cx| {
                if e.phase == TouchPhase::Started {
                    w.focus(&focus_touch, cx);
                }
                let Some(b) = touch_state.read(cx).bounds else { return };
                match e.phase {
                    TouchPhase::Started | TouchPhase::Moved => {
                        touch_state.update(cx, |s, cx| {
                            s.hold = Hold::Held;
                            cx.notify();
                        });
                        on_touch_value(at(e.position.x, b), w, cx);
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        touch_state.update(cx, |s, cx| {
                            s.hold = Hold::Free;
                            cx.notify();
                        });
                    }
                }
            })
            .child(rail(parallax::gpui::relative(1.), pal.veil(Veil::THUMB)))
            .child(rail(parallax::gpui::relative(f), ink_2))
            .child(
                // `.slider.moving .slider-knob { scale: var(--stretch) 1 }`.
                div()
                    .id(SharedString::from(format!("{}-knob", self.id)))
                    .absolute()
                    .top(px((hit_h - knob) / 2.))
                    .left(parallax::gpui::relative(f))
                    .ml(px(-knob / 2.))
                    .size(px(knob))
                    .rounded_full()
                    .bg(ink)
                    .scale_x(if held { 1. + KNOB_STRETCH } else { 1. })
                    .transition(Props::SCALE, timing(HOVER_MS, EASE_OUT)),
            )
            .child(
                canvas(
                    move |bounds, _, cx| state.update(cx, |s, _| s.bounds = Some(bounds)),
                    move |_, _, window, cx| {
                        if paint_state.read(cx).hold != Hold::Held {
                            return;
                        }
                        let (moved, released) = (paint_state.clone(), paint_state.clone());
                        let on_drag = on_drag.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                            let Some(b) = moved.read(cx).bounds else { return };
                            if phase.bubble() && e.dragging() {
                                on_drag(at(e.position.x, b), w, cx);
                            }
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase.bubble() {
                                released.update(cx, |s, cx| {
                                    s.hold = Hold::Free;
                                    cx.notify();
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

/// `.swatches`: a row of colour wells, one ringed in violet when chosen (`None` is "no colour").
#[derive(IntoElement)]
pub struct Swatches {
    id: SharedString,
    label: SharedString,
    colors: Vec<Option<u32>>,
    chosen: Option<Option<u32>>,
    on_pick: OnValue<Option<u32>>,
}

impl Swatches {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        colors: impl IntoIterator<Item = Option<u32>>,
        chosen: Option<Option<u32>>,
        on_pick: impl Fn(Option<u32>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            colors: colors.into_iter().collect(),
            chosen,
            on_pick: Rc::new(on_pick),
        }
    }
}

impl RenderOnce for Swatches {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ring = 2. + 1.5;
        let wells: Vec<_> = self
            .colors
            .into_iter()
            .enumerate()
            .map(|(ix, color)| {
                let on = self.chosen == Some(color);
                let pick = self.on_pick.clone();
                let id = SharedString::from(format!("{}-{ix}", self.id));
                let well_focus = window
                    .use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone();
                let pick_key = pick.clone();
                let well = div()
                    .id(id.clone())
                    .role(Role::RadioButton)
                    .aria_label(match color {
                        Some(hex) => SharedString::from(format!("#{hex:06X}")),
                        None => "None".into(),
                    })
                    .aria_selected(on)
                    .track_focus(&well_focus)
                    .on_key_down(move |e: &parallax::gpui::KeyDownEvent, w, cx| {
                        if matches!(e.keystroke.key.as_str(), "enter" | " ") {
                            pick_key(color, w, cx);
                        }
                    })
                    .relative()
                    .size(px(Grid::SWATCH))
                    .rounded(px(Grid::INNER_RADIUS))
                    .cursor_pointer()
                    .map(|d| match color {
                        Some(hex) => d.bg(rgb(hex)),
                        // No colour: a well with a slash across it.
                        None => d.bg(palette(cx).veil(Veil::WELL)).flex().items_center().justify_center().child(
                            glyph(IconGlyph::Close).size(px(Grid::ICON * 0.75)),
                        ),
                    })
                    .when(on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-ring))
                                .left(px(-ring))
                                .size(px(Grid::SWATCH + ring * 2.))
                                .rounded(px(Grid::INNER_RADIUS + ring))
                                .border(px(1.5))
                                .border_color(palette(cx).violet_h()),
                        )
                    })
                    .on_click(move |_, w, cx| pick(color, w, cx));
                // The well stays 20px; its hit box is the 24px minimum target, centred.
                let well = pressable(id.clone(), false, well, |d| {
                    d.min_w(px(Grid::MIN_TARGET)).min_h(px(Grid::MIN_TARGET)).items_center().justify_center()
                }, window, cx)
                .into_any_element();
                // A colour well's context menu copies its hex to the clipboard.
                match color {
                    Some(hex) => ctx_menu(
                        ElementId::Name(SharedString::from(format!("{id}-ctx"))),
                        "Colour",
                        well,
                        vec![MenuItem::new(format!("Copy #{hex:06X}")).on_select(move |_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(format!("#{hex:06X}")));
                        })],
                    )
                    .into_any_element(),
                    None => well,
                }
            })
            .collect();
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .aria_label(self.label)
            .flex()
            .justify_between()
            .py(px(Grid::U))
            .px(px(2.))
            .text_color(palette(cx).ink2_h())
            .children(wells)
    }
}

/// `.tile`: a well with a drawing on paper and a small label; violet when chosen.
#[derive(IntoElement)]
pub struct Tile {
    id: SharedString,
    label: SharedString,
    on: bool,
    paper: AnyElement,
    on_click: Handler,
}

impl Tile {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        on: bool,
        paper: impl IntoElement,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), label: label.into(), on, paper: paper.into_any_element(), on_click: Rc::new(on_click) }
    }
}

impl RenderOnce for Tile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let click = self.on_click;
        let (over, on_hover) = hovered(&self.id, window, cx);
        let tile = div()
            .id(self.id.clone())
            .role(Role::RadioButton)
            .aria_label(self.label.clone())
            .aria_selected(self.on)
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(Grid::U * 1.5))
            .pt(px(Grid::U * 1.5))
            .px(px(Grid::U * 1.5))
            .pb(px(Grid::U * 2.))
            .rounded(px(Grid::CONTROL_RADIUS))
            .border(px(1.5))
            .cursor_pointer()
            .text_size(px(Grid::TEXT_SMALL))
            .text_color(palette(cx).ink_h())
            .map(|d| match (self.on, over) {
                (true, _) => {
                    let pal = palette(cx);
                    d.bg(rgb(pal.violet_on)).border_color(pal.violet_h())
                }
                (false, over) => d
                    .bg(palette(cx).veil(if over { Veil::WELL_HOVER } else { Veil::WELL }))
                    .border_color(parallax::gpui::transparent_black()),
            })
            .on_hover(on_hover)
            .on_click(move |e, w, cx| click(e, w, cx))
            .child(self.paper)
            .child(self.label)
            .transition(Props::COLORS, hover());
        pressable(self.id, false, tile, |d| d.flex_1().min_w_0(), window, cx)
    }
}

/// `.fit`: a mint dot when the figure fits, amber when it does not, the words, and an optional action.
pub fn fit_status(cx: &App, fits: bool, text: impl Into<SharedString>, action: Option<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(Grid::U * 2.))
        .min_h(px(Grid::CONTROL_H))
        .child(dot(if fits { palette(cx).mint } else { palette(cx).amber }))
        .child(div().flex_1().min_w_0().child(text.into()))
        .children(action)
}

/// A status dot (`.save i`, `.fit > i`): six pixels of a semantic colour.
pub fn dot(hex: u32) -> Div {
    div().flex_none().size(px(Grid::U * 1.5)).rounded_full().bg(rgb(hex))
}

/// `.row`: the label left in ink-2, the control right.
pub fn row(cx: &App, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(Grid::U * 3.))
        .min_h(px(Grid::CONTROL_H))
        .child(div().whitespace_nowrap().text_color(palette(cx).ink2_h()).child(label.into()))
        .child(control)
}

/// `.row-ctl`: a row's control column.
pub fn row_ctl(control: impl IntoElement) -> Div {
    div().flex().w(px(Grid::ROW_CTL_W)).child(control)
}

/// `.value`: a number shown in a row.
pub fn value(text: impl Into<SharedString>) -> Div {
    div().child(text.into())
}

/// `.col`: a small ink-2 label over its control, for controls that share a row.
pub fn col(cx: &App, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(Grid::U))
        .flex_1()
        .flex_basis(px(0.))
        .min_w_0()
        .child(div().text_size(px(Grid::TEXT_SMALL)).text_color(palette(cx).ink2_h()).child(label.into()))
        .child(control)
}

/// `.cols`: equal columns `INSPECTOR_ROW_GAP` apart.
pub fn cols(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div().flex().gap(px(Grid::INSPECTOR_ROW_GAP)).children(children)
}

/// `.group`: equal buttons one unit apart.
pub fn group(children: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .flex()
        .gap(px(Grid::U))
        .children(children.into_iter().map(|c| div().flex_1().flex_basis(px(0.)).flex().child(c)))
}

/// `.pair`: a growing control and a fixed one.
pub fn pair(grow: impl IntoElement, fixed: impl IntoElement, fixed_w: Option<f32>) -> Div {
    div()
        .flex()
        .gap(px(Grid::INSPECTOR_ROW_GAP))
        .child(div().flex_1().min_w_0().child(grow))
        .child(div().flex_none().when_some(fixed_w, |d, w| d.w(px(w))).child(fixed))
}

/// `.section`: a 13px medium title over rows `INSPECTOR_ROW_GAP` apart; sections are separated by space
/// alone.
pub fn section(cx: &App, title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_ROW_GAP))
        .child(
            div()
                .text_size(px(Grid::TEXT_LABEL))
                .font_weight(parallax::gpui::FontWeight::MEDIUM)
                .text_color(palette(cx).ink_h())
                .child(title.into()),
        )
}

/// A section that folds, as Pages' inspector sections do: the title behind a chevron that turns to point
/// at it while folded, an optional control at the header's end (it stays while folded), and the body
/// while open. The window keeps whether it is open (`{id}-open`); it starts as `open`.
pub fn disclosure(
    id: &'static str,
    title: &'static str,
    open: bool,
    control: Option<AnyElement>,
    body: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let state = window.use_keyed_state(SharedString::from(format!("{id}-open")), cx, move |_, _| open);
    let open = *state.read(cx);
    let turn = if open { 0. } else { -std::f32::consts::FRAC_PI_2 };
    let chevron = div()
        .id(SharedString::from(format!("{id}-chevron")))
        .flex()
        .text_color(palette(cx).ink2_h())
        .rotate(parallax::gpui::radians(turn))
        .child(glyph(IconGlyph::Chevron))
        .transition(Props::ROTATE, timing(OPEN_MS, EASE_OUT));
    let focus = window
        .use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let state_key = state.clone();
    let header = div()
        .id(id)
        .role(Role::Button)
        .aria_label(title)
        .aria_expanded(open)
        .track_focus(&focus)
        .flex()
        .items_center()
        .gap(px(Grid::U))
        .min_h(px(Grid::CONTROL_H))
        .cursor_pointer()
        .on_key_down(move |e: &parallax::gpui::KeyDownEvent, _, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | " ") {
                state_key.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            }
        })
        .on_click(move |_, _, cx| {
            state.update(cx, |open, cx| {
                *open = !*open;
                cx.notify();
            })
        })
        .child(chevron)
        .child(
            div()
                .text_size(px(Grid::TEXT_LABEL))
                .font_weight(parallax::gpui::FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(palette(cx).ink_h())
                .child(title),
        );
    div()
        .flex()
        .flex_col()
        .gap(px(Grid::INSPECTOR_ROW_GAP))
        .child(div().flex().items_center().justify_between().gap(px(Grid::U * 3.)).child(header).children(control.map(|c| div().flex().w(px(Grid::PAIR_STEPPER_W)).child(c))))
        .when(open, |d| d.child(div().flex().flex_col().gap(px(Grid::INSPECTOR_ROW_GAP)).child(body)))
}

/// `.empty`: what a panel says when there is nothing to edit.
pub fn empty(cx: &App, text: impl Into<SharedString>) -> Div {
    div().text_color(palette(cx).ink2_h()).child(text.into())
}

/// `Swap`: changing `key` overlaps the old content leaving with the new arriving.
pub fn swap(
    id: &'static str,
    key: impl Into<SharedString>,
    build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> Presence {
    Presence::new(id, div().relative().w_full())
        .entering(overlap_in())
        .exiting(overlap_out())
        .child(key.into(), build)
}

/// A point inside an element, as fractions of its size: where floating glass grows from.
pub fn anchor(x: f32, y: f32) -> Point<f32> {
    point(x, y)
}

/// A contextual right-click (and long-press / Shift+F10) menu around `child`: plain menu at the
/// pointer, never the lifted preview (lifting a canvas or a bar would be absurd). Left clicks
/// pass through to the child untouched. Every surface that has something to offer wraps itself
/// in this; surfaces with nothing to offer don't, so the menu is never empty.
pub fn ctx_menu(
    id: impl Into<ElementId>,
    label: &'static str,
    child: impl IntoElement,
    items: Vec<MenuItem>,
) -> ContextMenu {
    ContextMenu::new(id.into())
        .accessibility_label(label)
        .preview_on(PreviewOn::Never)
        .child(child)
        .items(items)
}
