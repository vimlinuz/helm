//! Native Linux workspace shell.
mod syntax;
mod theme;
mod workspace;
use gpui_kit::{component::TitleBar, *};
use workspace::Workspace;

pub fn run(
    session: helm_core::Session,
    store: Box<dyn helm_core::SessionStore>,
    agents: Box<dyn helm_core::provider::Provider>,
) {
    application().with_assets(assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        syntax::register_languages();
        theme::init(session.light, session.zoom_steps, cx);
        workspace::bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let preferred = size(px(1440.), px(1024.));
        let initial = cx.primary_display().map_or(preferred, |display| {
            let available = display.visible_bounds().size;
            size(
                preferred.width.min(available.width - px(48.)),
                preferred.height.min(available.height - px(64.)),
            )
        });
        let bounds = Bounds::centered(None, initial, cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(900.), px(540.))),
                app_id: Some("helm".into()),
                window_decorations: Some(WindowDecorations::Client),
                ..TitleBar::window_options()
            },
            cx,
            move |window, cx| {
                window.set_window_title("Helm");
                cx.new(|cx| Workspace::new(session, store, agents, window, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
