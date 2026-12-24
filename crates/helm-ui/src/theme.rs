//! Shared visual language: tokens, geometry and small presentation primitives.
//!
//! The palette stays close to Helm's neutral slate identity while borrowing
//! t3code's compact geometry: quiet chrome, high-contrast muted text, distinct
//! hover/selection surfaces and small semantic badges instead of heavy borders.
use gpui_kit::{
    component::{ActiveTheme, Theme, ThemeMode},
    *,
};

pub const UI: &str = "Inter";
pub const CODE: &str = "JetBrains Mono";

/// Compact geometry shared by the sidebar, panels, pickers and composer.
pub const BADGE_RADIUS: Pixels = px(5.);
pub const CONTROL_RADIUS: Pixels = px(8.);
pub const SURFACE_RADIUS: Pixels = px(12.);
pub const INSET: Pixels = px(8.);
pub const ROW_INSET: Pixels = px(6.);
pub const ROW_HEIGHT: Pixels = px(30.);
pub const CONTROL_GAP: Pixels = px(4.);
pub const SECTION_GAP: Pixels = px(8.);

pub fn scaled(size: f32) -> Rems {
    rems(size / 16.)
}

pub fn set_zoom(steps: i8, cx: &mut App) {
    let scale = 1. + f32::from(steps.clamp(-2, 3)) / 10.;
    let theme = Theme::global_mut(cx);
    theme.font_size = px(16. * scale);
    theme.mono_font_size = px(13. * scale);
}

pub fn init(light: bool, zoom: i8, cx: &mut App) {
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
    set_zoom(zoom, cx);
    Theme::update(cx, |theme| {
        theme.radius = CONTROL_RADIUS;
        theme.radius_lg = SURFACE_RADIUS;
        theme.font_family = UI.into();
        theme.mono_font_family = CODE.into();
        let palette = if light {
            light_palette()
        } else {
            dark_palette()
        };
        theme.colors = palette;
        theme.tokens = (&palette).into();
        crate::syntax::apply_palette(std::sync::Arc::make_mut(&mut theme.highlight_theme), light);
    });
}

fn shared(c: &mut gpui_kit::component::ThemeColor) {
    c.title_bar = c.sidebar;
    c.title_bar_border = c.sidebar_border;
    c.popover_foreground = c.foreground;
    c.sidebar_foreground = c.foreground;
    c.accent_foreground = c.foreground;
    c.secondary_foreground = c.foreground;
    c.tab_active_foreground = c.foreground;
    c.list_highlight_foreground = c.primary;
    c.link = c.primary;
    c.link_hover = c.primary;
    c.link_active = c.primary;
    c.caret = c.primary;
    c.selection = c.primary.opacity(0.22);
    c.drop_target = c.primary.opacity(0.16);
    c.sidebar_accent = c.list_active;
    c.sidebar_accent_foreground = c.foreground;
    c.list = c.background;
    c.list_hover = c.muted;
    c.list_active = c.muted;
    c.list_active_border = c.border;
    c.table_hover = c.accent;
    c.table_active = c.list_active;
    c.table_row_border = c.border;
    c.group_box = c.muted;
    c.group_box_foreground = c.foreground;
    c.description_list_label = c.muted;
    c.description_list_label_foreground = c.muted_foreground;
    c.slider_bar = c.border;
    c.slider_thumb = c.primary;
    c.switch = c.border;
    c.switch_thumb = c.foreground;
    c.scrollbar_thumb = c.border;

    c.button_primary = c.primary;
    c.button_primary_foreground = c.primary_foreground;
    c.button_primary_hover = c.primary_hover;
    c.button_primary_active = c.primary_active;
    c.button_danger = c.danger;
    c.button_danger_foreground = c.danger_foreground;
    c.button_danger_hover = c.danger;
    c.button_danger_active = c.danger;
}

fn light_palette() -> gpui_kit::component::ThemeColor {
    use gpui_kit::component::ThemeColor;
    let mut c = ThemeColor::default();
    c.background = rgb(0xfafbfd).into();
    c.sidebar = rgb(0xf0f2f6).into();
    c.sidebar_border = rgb(0xe1e6ee).into();
    c.border = rgb(0xd6dde7).into();
    c.input = rgb(0xc5cfdd).into();
    c.popover = rgb(0xffffff).into();
    c.muted = rgb(0xffffff).into();
    c.accent = rgb(0xe2e8f1).into();
    c.foreground = rgb(0x1a2430).into();
    c.muted_foreground = rgb(0x4b5a6a).into();
    c.primary = rgb(0x155fa5).into();
    c.primary_foreground = rgb(0xffffff).into();
    c.primary_hover = rgb(0x124e88).into();
    c.primary_active = rgb(0x0e3965).into();
    c.ring = c.primary;
    c.warning = rgb(0x975706).into();
    c.warning_foreground = rgb(0xffffff).into();
    c.success = rgb(0x1b7045).into();
    c.success_foreground = rgb(0xffffff).into();
    c.danger = rgb(0xb53641).into();
    c.danger_foreground = rgb(0xffffff).into();
    c.button = c.muted;
    c.button_hover = c.accent;
    c.button_active = c.list_active;
    c.button_foreground = c.foreground;
    c.scrollbar_thumb = rgb(0xc3ccd8).into();
    c.scrollbar_thumb_hover = rgb(0xa7b4c4).into();
    shared(&mut c);
    c
}

fn dark_palette() -> gpui_kit::component::ThemeColor {
    use gpui_kit::component::ThemeColor;
    let mut c = ThemeColor::default();
    c.background = rgb(0x16181b).into();
    c.sidebar = rgb(0x111316).into();
    c.sidebar_border = rgb(0x292e35).into();
    c.border = rgb(0x31373f).into();
    c.input = rgb(0x3a414b).into();
    c.popover = rgb(0x1e2228).into();
    c.muted = rgb(0x1e2228).into();
    c.accent = rgb(0x2c323b).into();
    c.foreground = rgb(0xe8eaee).into();
    c.muted_foreground = rgb(0xa2aab7).into();
    c.primary = rgb(0x86c7ff).into();
    c.primary_foreground = rgb(0x0b1724).into();
    c.primary_hover = rgb(0xa2d4ff).into();
    c.primary_active = rgb(0x6eb7f7).into();
    c.ring = c.primary;
    c.warning = rgb(0xf0b454).into();
    c.warning_foreground = rgb(0x1b1408).into();
    c.success = rgb(0x7ed1a0).into();
    c.success_foreground = rgb(0x0b1d13).into();
    c.danger = rgb(0xf08d8d).into();
    c.danger_foreground = rgb(0x210e0e).into();
    c.button = c.muted;
    c.button_hover = c.accent;
    c.button_active = c.list_active;
    c.button_foreground = c.foreground;
    c.scrollbar_thumb = rgb(0x444b56).into();
    c.scrollbar_thumb_hover = rgb(0x5b6472).into();
    shared(&mut c);
    c
}

/// Raised row surface, lighter than the sidebar chrome in both themes.
pub fn row_surface(cx: &App) -> Hsla {
    cx.theme().colors.muted
}

/// Quiet hover surface for list rows.
pub fn row_hover(cx: &App) -> Hsla {
    row_surface(cx).opacity(0.68)
}

/// Active list row surface.
pub fn row_selected(cx: &App) -> Hsla {
    row_surface(cx)
}

/// Semantic badge using a tinted surface and readable foreground.
pub fn badge(label: impl Into<String>, color: Hsla, foreground: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .rounded(BADGE_RADIUS)
        .px(px(5.))
        .py(px(1.))
        .text_size(scaled(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(foreground)
        .bg(color.opacity(0.14))
        .child(label.into())
}

/// Small uppercase-ish metadata label used for section headings and counts.
pub fn section_label(label: impl Into<String>, cx: &App) -> Div {
    div()
        .text_size(scaled(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(label.into())
}

/// Monospace keycap for shortcuts and keyboard hints.
pub fn keycap(keys: impl Into<String>, cx: &App) -> Div {
    let c = &cx.theme().colors;
    div()
        .flex_shrink_0()
        .font_family(CODE)
        .text_size(scaled(11.))
        .text_color(c.muted_foreground)
        .bg(c.muted)
        .border_1()
        .border_color(c.border)
        .rounded(BADGE_RADIUS)
        .px(px(5.))
        .py(px(1.))
        .child(keys.into())
}

/// Quiet padded empty/loading state shared by sidebar panels and review views.
pub fn empty_state(message: impl Into<String>, cx: &App) -> Div {
    let c = &cx.theme().colors;
    div()
        .p(px(14.))
        .rounded(CONTROL_RADIUS)
        .bg(c.muted.opacity(0.55))
        .text_size(scaled(12.))
        .text_color(c.muted_foreground)
        .child(message.into())
}
