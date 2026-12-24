use gpui_kit::{
    component::{Theme, ThemeMode},
    *,
};

pub const UI: &str = "Inter";
pub const CODE: &str = "JetBrains Mono";

pub const BADGE_RADIUS: Pixels = px(6.);
pub const CONTROL_RADIUS: Pixels = px(8.);
pub const SURFACE_RADIUS: Pixels = px(12.);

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
    let theme = Theme::global_mut(cx);
    crate::syntax::apply_palette(std::sync::Arc::make_mut(&mut theme.highlight_theme), light);
    theme.radius = CONTROL_RADIUS;
    theme.radius_lg = SURFACE_RADIUS;
    theme.font_family = UI.into();
    theme.mono_font_family = CODE.into();
    let c = &mut theme.colors;
    if light {
        c.background = rgb(0xfafbfd).into();
        c.sidebar = rgb(0xeff2f6).into();
        c.title_bar = c.sidebar;
        c.foreground = rgb(0x182432).into();
        c.muted_foreground = rgb(0x4e6071).into();
        c.border = rgb(0xcbd3dd).into();
        c.title_bar_border = c.border;
        c.sidebar_border = c.border;
        c.muted = rgb(0xe5ebf2).into();
        c.accent = rgb(0xd7e6fa).into();
        c.primary = rgb(0x155fa5).into();
        c.primary_foreground = rgb(0xffffff).into();
        c.ring = c.primary;
        c.warning = rgb(0x945200).into();
        c.success = rgb(0x176a3f).into();
        theme.tokens.button_primary.background = c.primary.into();
        theme.tokens.button_primary_hover.background = rgb(0x124e88).into();
        theme.tokens.button_primary_active.background = rgb(0x0e3965).into();
        return;
    }
    c.background = rgb(0x151719).into();
    c.sidebar = rgb(0x101214).into();
    c.title_bar = c.sidebar;
    c.foreground = rgb(0xe7e9ec).into();
    c.muted_foreground = rgb(0xa8afba).into();
    c.border = rgb(0x34383e).into();
    c.title_bar_border = c.border;
    c.sidebar_border = c.border;
    c.muted = rgb(0x202327).into();
    c.popover = c.muted;
    c.popover_foreground = c.foreground;
    c.accent = rgb(0x272b30).into();
    c.primary = rgb(0x86c7ff).into();
    c.primary_foreground = rgb(0x0a1622).into();
    c.ring = c.primary;
    c.warning = rgb(0xffbc57).into();
    theme.tokens.button_primary.background = c.primary.into();
    theme.tokens.button_primary_hover.background = rgb(0xa2d4ff).into();
    theme.tokens.button_primary_active.background = rgb(0x6eb7f7).into();
}
