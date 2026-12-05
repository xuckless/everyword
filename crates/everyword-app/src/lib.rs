//! `everyword` application shell built the Parallax 0.6 way.
//!
//! Design strategy: one unified cross-platform look built from Parallax's generic widget library
//! (`Theme::neutral` transformed as data) with frosted glass `BackdropMaterial` on every container
//! and window background, soft light-gray workspace (never pure OLED black), and OS-natural
//! rounded window corners.

mod inspector;
mod theme;

use everyword_core::{
    Block, BlockId, BlockKind, Document, FontWeight, StyleDef, StyleId, TemplateKind, TextAlign,
    ThreeColumnBand,
};
use everyword_store::{SaveEvent, SaveState, Vault, transition_save_state};
use parallax::gpui::{
    App, Bounds, ClickEvent, Context, FontWeight as GpuiFontWeight, Hsla, MouseButton,
    MouseDownEvent, SharedString, Subscription, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions,
    div, prelude::*, px, rgb, size,
};
use parallax::widgets::{
    Appearance, Button, ButtonVariant, ControlSize, Root, SegmentItem, SegmentedControl, Theme,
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

/// Root view state for a single open document window.
pub struct EditorShell {
    pub(crate) document: Document,
    pub(crate) save_state: SaveState,
    inspector_tab: InspectorTab,
    pub(crate) selected_style: StyleId,
    selected_block: Option<BlockId>,
    vault: Option<Vault>,
    pub(crate) saved_style_sets: Vec<String>,
    pub(crate) status_note: Option<String>,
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

        Self {
            document,
            save_state: SaveState::Saved { revision: 1 },
            inspector_tab: InspectorTab::Styles,
            selected_style: StyleId::new("question"),
            selected_block,
            vault,
            saved_style_sets,
            status_note: None,
            _appearance_sync: appearance_sync,
        }
    }

    fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.save_state = transition_save_state(self.save_state.clone(), SaveEvent::Edited);
        cx.notify();
    }

    pub(crate) fn select_and_apply_style(&mut self, id: StyleId, cx: &mut Context<Self>) {
        self.selected_style = id.clone();
        if let Some(block_id) = self.selected_block {
            let _ = self.document.set_block_style(block_id, id);
            self.mark_dirty(cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn mutate_style(
        &mut self,
        id: &StyleId,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut StyleDef),
    ) {
        if let Some(def) = self.document.styles.get_mut(id) {
            f(def);
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn cycle_next_style(&mut self, id: &StyleId, cx: &mut Context<Self>) {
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
        self.mutate_style(id, cx, |def| def.next_style = next);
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

    pub(crate) fn load_style_set_from_vault(&mut self, slug: &str, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            return;
        };
        if let Ok(set) = vault.load_style_set(slug) {
            self.document.styles = set;
            self.status_note = Some(format!("Applied vault set '{slug}'"));
            self.mark_dirty(cx);
        }
    }

    pub(crate) fn load_template(&mut self, template: TemplateKind, cx: &mut Context<Self>) {
        self.document = Document::from_template(template);
        self.selected_block = self.document.blocks.first().map(|b| b.id);
        self.selected_style = self
            .document
            .blocks
            .first()
            .map(|b| b.style.clone())
            .unwrap_or_else(|| StyleId::new("body"));
        self.status_note = Some(format!("Loaded {} template", template.label()));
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
            // Themed client-side top bar with frosted glass, draggable area & window controls
            .child(
                div()
                    .h(px(50.))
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
                                        let anchor = this
                                            .selected_block
                                            .or_else(|| this.document.blocks.last().map(|b| b.id));
                                        if let Some(after_id) = anchor
                                            && let Ok(new_id) =
                                                this.document.insert_next_block_after(after_id)
                                        {
                                            this.selected_block = Some(new_id);
                                            if let Some(b) =
                                                this.document.blocks.iter().find(|b| b.id == new_id)
                                            {
                                                this.selected_style = b.style.clone();
                                            }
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
                                        if let Ok(new_id) = this.document.push_code_block(
                                            "rust",
                                            "// new code block",
                                            true,
                                        ) {
                                            this.selected_block = Some(new_id);
                                            this.selected_style = StyleId::new("code");
                                            this.mark_dirty(cx);
                                        }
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
            // Main split: paginated document canvas + right-side frosted Style Studio Inspector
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
                                    .rounded(px(4.))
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
                                    // Document body blocks (click any block to select it for styling)
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.))
                                            .children(self.document.blocks.iter().zip(prefixes).map(
                                                |(block, prefix)| {
                                                    let block_id = block.id;
                                                    let block_style = block.style.clone();
                                                    let style = self.document.styles.get(&block.style);
                                                    let is_selected =
                                                        self.selected_block == Some(block_id);
                                                    render_block(
                                                        block,
                                                        style,
                                                        prefix.as_deref(),
                                                        is_selected,
                                                        primary,
                                                    )
                                                    .id(SharedString::from(format!(
                                                        "block-{}",
                                                        block_id.0
                                                    )))
                                                    .on_click(cx.listener(
                                                        move |this, _: &ClickEvent, _, cx| {
                                                            this.selected_block = Some(block_id);
                                                            this.selected_style =
                                                                block_style.clone();
                                                            cx.notify();
                                                        },
                                                    ))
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
                            .w(px(300.))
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
                                InspectorTab::Styles => {
                                    inspector::render_styles_tab(self, muted_fg, primary, cx)
                                }
                                InspectorTab::Studio => {
                                    inspector::render_studio_tab(self, muted_fg, border, cx)
                                }
                                InspectorTab::Templates => {
                                    inspector::render_templates_tab(self, muted_fg, cx)
                                }
                            }),
                    ),
            )
            .into_any_element()
    }
}

fn render_three_column_band(
    band: &ThreeColumnBand,
    color: Hsla,
    border: Hsla,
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
    let bounds = Bounds::centered(None, size(px(1160.), px(880.)), cx);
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
