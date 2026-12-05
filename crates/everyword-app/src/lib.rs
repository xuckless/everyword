//! `everyword` application shell built on `xuckless/parallax`.
//!
//! Layout follows Apple Pages: top toolbar, centered paginated canvas with 3-column header and
//! footer bands, and a right-hand style inspector driven by `everyword_core::StyleSet`.

use everyword_core::{Block, BlockKind, Document, FontWeight, StyleDef, ThreeColumnBand};
use everyword_store::SaveState;
use parallax::gpui::{
    App, Bounds, Context, FontWeight as GpuiFontWeight, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};
use parallax::widgets::{Appearance, Root, Theme};

/// Root view state for a single open document window.
pub struct EditorShell {
    document: Document,
    save_state: SaveState,
}

impl EditorShell {
    fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            document: Document::sample_assignment(),
            save_state: SaveState::Saved { revision: 1 },
        }
    }

    fn save_badge(&self) -> String {
        match &self.save_state {
            SaveState::Saved { revision } => format!("Saved · rev {revision}"),
            SaveState::Dirty { revision } => format!("Editing · rev {revision}"),
            SaveState::Saving { revision } => format!("Saving · rev {revision}"),
            SaveState::Failed { reason, .. } => format!("Save failed: {reason}"),
        }
    }
}

impl Render for EditorShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Ok(theme) = Theme::try_global(cx) else {
            return div().child("Theme not initialized").into_any_element();
        };

        let bg = theme.colors.muted;
        let surface = theme.colors.surface;
        let fg = theme.colors.foreground;
        let muted_fg = theme.colors.muted_foreground;
        let border = theme.colors.border;

        let prefixes = self.document.resolved_prefixes();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            // Top toolbar
            .child(
                div()
                    .h(px(44.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(surface)
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().font_weight(GpuiFontWeight::SEMIBOLD).child(self.document.title.clone()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted_fg)
                                    .child(format!("Style Set: {}", self.document.styles.name)),
                            ),
                    )
                    .child(div().text_sm().text_color(muted_fg).child(self.save_badge())),
            )
            // Main split: paginated document canvas + right-side Style Inspector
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
                    // Right-side Style Inspector
                    .child(
                        div()
                            .w(px(260.))
                            .bg(surface)
                            .border_l_1()
                            .border_color(border)
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .font_weight(GpuiFontWeight::SEMIBOLD)
                                    .child("Styles"),
                            )
                            .children(self.document.styles.iter().map(|style| {
                                let flow = style
                                    .next_style
                                    .as_ref()
                                    .map(|next| format!("Enter -> {}", next.as_str()))
                                    .unwrap_or_else(|| "Enter -> same".to_string());
                                div()
                                    .p(px(8.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .font_weight(GpuiFontWeight::MEDIUM)
                                            .child(style.name.clone()),
                                    )
                                    .child(div().text_xs().text_color(muted_fg).child(flow))
                            })),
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
            container = container.border_l(px(def.decoration.left_accent_pt)).border_color(rgb(accent));
        } else if let Some(border_rgb) = def.decoration.border_rgb {
            container = container.border(px(def.decoration.border_pt)).border_color(rgb(border_rgb));
        }
    }

    match &block.kind {
        BlockKind::Paragraph { .. } => {
            let body = block.plain_text();
            let text = match prefix {
                Some(p) => format!("{p}{body}"),
                None => body,
            };
            container.child(text)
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

/// Initializes Parallax widgets and installs the neutral light theme.
pub fn launch(cx: &mut App) {
    parallax::widgets::init(cx);
    match parallax::platform::behaviour::current_behaviour() {
        Ok(behaviour) => Theme::neutral(Appearance::Light, &behaviour).set(cx),
        Err(error) => log::error!("cannot resolve platform behaviour: {error}"),
    }
    cx.activate(true);
}

/// Opens the primary `everyword` window wrapped in [`Root`] so overlays work out of the box.
pub fn open_window(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1100.), px(860.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        let shell = cx.new(EditorShell::new);
        cx.new(|cx| Root::new(shell, window, cx))
    });
    if let Err(error) = opened {
        log::error!("cannot open everyword window: {error:#}");
    }
}
