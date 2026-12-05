//! `everyword` application shell built the Parallax 0.6 way.
//!
//! Design strategy: one unified cross-platform look built from Parallax's generic widget library
//! (`Theme::neutral` transformed as data) with frosted glass `BackdropMaterial` on every container
//! and window background. OS-native UI is reserved strictly for OS dialogs/pickers/functions.

use everyword_core::{Block, BlockKind, Document, FontWeight, StyleDef, StyleId, ThreeColumnBand};
use everyword_store::{SaveEvent, SaveState, transition_save_state};
use parallax::gpui::{
    App, BackdropMaterial, Bounds, ClickEvent, Context, FontWeight as GpuiFontWeight, MouseButton,
    MouseDownEvent, SharedString, Subscription, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions,
    div, prelude::*, px, rgb, size,
};
use parallax::widgets::{
    Appearance, Button, ButtonVariant, Card, ControlSize, Root, SegmentItem, SegmentedControl,
    Theme,
};

/// Explicit state enum for the right-side Apple Pages Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Styles,
    Page,
}

impl InspectorTab {
    const ALL: [(Self, &'static str); 2] = [(Self::Styles, "Styles"), (Self::Page, "Page")];

    fn index(self) -> usize {
        match self {
            Self::Styles => 0,
            Self::Page => 1,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Page,
            _ => Self::Styles,
        }
    }
}

/// Root view state for a single open document window.
pub struct EditorShell {
    document: Document,
    save_state: SaveState,
    inspector_tab: InspectorTab,
    selected_style: StyleId,
    _appearance_sync: Option<Subscription>,
}

impl EditorShell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let document = Document::sample_assignment();
        let appearance_sync = parallax::platform::behaviour::current_behaviour()
            .ok()
            .map(|row| {
                Theme::sync_system_appearance(window, cx, move |appearance| {
                    everyword_theme(appearance, &row)
                })
            });

        Self {
            document,
            save_state: SaveState::Saved { revision: 1 },
            inspector_tab: InspectorTab::Styles,
            selected_style: StyleId::new("question"),
            _appearance_sync: appearance_sync,
        }
    }

    fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::Edited);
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

        let bg = theme.colors.muted;
        let surface = theme.colors.surface;
        let fg = theme.colors.foreground;
        let muted_fg = theme.colors.muted_foreground;
        let border = theme.colors.border;
        let bg_glass = frosted_backdrop(bg, 22., 0.16);
        let container_glass = frosted_backdrop(surface, 18., 0.24);
        let is_dirty = matches!(self.save_state, SaveState::Dirty { .. } | SaveState::Failed { .. });
        let is_maximized = window.is_maximized();

        let prefixes = self.document.resolved_prefixes();
        let view = cx.entity().clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .backdrop(bg_glass)
            .text_color(fg)
            // Themed client-side top bar with frosted glass, draggable area & window controls
            .child(
                div()
                    .h(px(52.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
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
                            .gap(px(12.))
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
                                    .font_weight(GpuiFontWeight::SEMIBOLD)
                                    .child(self.document.title.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted_fg)
                                    .child(format!("Style Set: {}", self.document.styles.name)),
                            ),
                    )
                    // Document actions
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
                                    .child("+ Next Block")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if let Some(last_id) = this.document.blocks.last().map(|b| b.id) {
                                            let _ = this.document.insert_next_block_after(last_id);
                                            this.mark_dirty(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("add-code-block")
                                    .size(ControlSize::Small)
                                    .variant(ButtonVariant::Ghost)
                                    .accessibility_label("Insert in-house code block")
                                    .child("+ Code")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        let _ = this.document.push_code_block(
                                            "rust",
                                            "// new code block",
                                            true,
                                        );
                                        this.mark_dirty(cx);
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
                                    .accessibility_label("Save document")
                                    .child(self.save_label())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        let rev = match this.save_state {
                                            SaveState::Saved { revision }
                                            | SaveState::Dirty { revision }
                                            | SaveState::Saving { revision }
                                            | SaveState::Failed { revision, .. } => revision,
                                        };
                                        this.save_state = transition_save_state(
                                            this.save_state.clone(),
                                            SaveEvent::FlushStarted,
                                        );
                                        this.save_state = transition_save_state(
                                            this.save_state.clone(),
                                            SaveEvent::FlushSucceeded {
                                                flushed_revision: rev,
                                            },
                                        );
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Subtle separator between document actions and window controls
                    .child(div().w(px(1.)).h(px(20.)).bg(border))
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
            // Main split: paginated document canvas + right-side Apple Pages Inspector
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_row()
                    // Paginated canvas
                    .child(
                        div()
                            .flex_1()
                            .p(px(28.))
                            .flex()
                            .justify_center()
                            .items_start()
                            .child(
                                div()
                                    .w(px(self.document.page_setup.width_pt))
                                    .min_h(px(self.document.page_setup.height_pt))
                                    .bg(rgb(0xffffff))
                                    .border_1()
                                    .border_color(border)
                                    .p(px(self.document.page_setup.margins.left_pt * 0.65))
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .gap(px(20.))
                                    // 3-column Header (Apple Pages style)
                                    .child(render_three_column_band(
                                        &self.document.header_footer.header,
                                        muted_fg,
                                        border,
                                        true,
                                    ))
                                    // Document body blocks
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.))
                                            .children(self.document.blocks.iter().zip(prefixes).map(
                                                |(block, prefix)| {
                                                    let style = self.document.styles.get(&block.style);
                                                    render_block(block, style, prefix.as_deref())
                                                },
                                            )),
                                    )
                                    // 3-column Footer (Apple Pages style)
                                    .child(render_three_column_band(
                                        &self.document.header_footer.footer,
                                        muted_fg,
                                        border,
                                        false,
                                    )),
                            ),
                    )
                    // Right-side Inspector container with frosted glass backdrop
                    .child(
                        div()
                            .w(px(280.))
                            .backdrop(container_glass)
                            .border_l_1()
                            .border_color(border)
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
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
                                            this.inspector_tab = InspectorTab::from_index(index);
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(match self.inspector_tab {
                                InspectorTab::Styles => div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .children(self.document.styles.iter().map(|style| {
                                        let id = style.id.clone();
                                        let is_selected = self.selected_style == id;
                                        let flow = style
                                            .next_style
                                            .as_ref()
                                            .map(|next| format!("Enter -> {}", next.as_str()))
                                            .unwrap_or_else(|| "Enter -> same".to_string());
                                        let card_id = SharedString::from(format!("style-{}", id.as_str()));
                                        Card::new(card_id)
                                            .accessibility_label(format!("Select style {}", style.name))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.selected_style = id.clone();
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .font_weight(if is_selected {
                                                                GpuiFontWeight::BOLD
                                                            } else {
                                                                GpuiFontWeight::MEDIUM
                                                            })
                                                            .child(style.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted_fg)
                                                            .child(flow),
                                                    ),
                                            )
                                    }))
                                    .into_any_element(),
                                InspectorTab::Page => Card::new("page-metrics")
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .text_sm()
                                            .child(format!(
                                                "Page: {:.0} × {:.0} pt",
                                                self.document.page_setup.width_pt,
                                                self.document.page_setup.height_pt
                                            ))
                                            .child(format!(
                                                "Content: {:.0} × {:.0} pt",
                                                self.document.page_setup.content_width_pt(),
                                                self.document.page_setup.content_height_pt()
                                            ))
                                            .child(format!("Blocks: {}", self.document.blocks.len())),
                                    )
                                    .into_any_element(),
                            }),
                    ),
            )
            .into_any_element()
    }
}

fn render_three_column_band(
    band: &ThreeColumnBand,
    color: parallax::gpui::Hsla,
    border: parallax::gpui::Hsla,
    is_header: bool,
) -> parallax::gpui::Div {
    let row = div()
        .w_full()
        .py(px(6.))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .text_xs()
        .text_color(color)
        .child(div().flex_1().child(band.left.clone()))
        .child(div().flex_1().flex().justify_center().child(band.center.clone()))
        .child(div().flex_1().flex().justify_end().child(band.right.clone()));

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
) -> parallax::gpui::Div {
    let mut container = div().w_full().flex().flex_col();

    if let Some(def) = style {
        container = container
            .text_size(px(def.font_size_pt))
            .text_color(rgb(def.text_rgb))
            .font_weight(map_weight(def.font_weight));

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

    match &block.kind {
        BlockKind::Paragraph { .. } => {
            let body = block.plain_text();
            let text = match prefix {
                Some(p) => format!("{p}{body}"),
                None => body,
            };
            container.child(if text.is_empty() {
                "Type here...".to_string()
            } else {
                text
            })
        }
        BlockKind::Code(code) => container
            .gap(px(4.))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x6b7280))
                    .child(code.language.clone()),
            )
            .child(code.source.clone()),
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

/// Unified `everyword` theme across all platforms, derived from Parallax's neutral baseline.
fn everyword_theme(
    appearance: Appearance,
    behaviour: &parallax::platform::behaviour::Behaviour,
) -> Theme {
    let mut theme = Theme::neutral(appearance, behaviour);
    theme.colors.primary = rgb(0x2563eb).into();
    theme.size.min_touch_target = px(36.);
    theme
}

/// Frosted glass backdrop material with a clean theme-token solid fallback.
fn frosted_backdrop(
    tint: parallax::gpui::Hsla,
    frost: f32,
    milk: f32,
) -> BackdropMaterial {
    let mut material = BackdropMaterial::glass();
    material.frost = frost;
    material.milk = milk;
    material.tint = tint;
    material.fallback = tint;
    material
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
    let bounds = Bounds::centered(None, size(px(1140.), px(880.)), cx);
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
