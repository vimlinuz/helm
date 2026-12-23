mod sidebar;
use crate::theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, TitleBar,
        button::{Button, ButtonVariants},
        h_flex, h_resizable, resizable_panel, v_flex,
    },
    *,
};
use sidebar::{Navigation, Panel};

actions!(
    helm,
    [
        ToggleSidebar,
        ToggleChanges,
        CloseWindow,
        NewThread,
        AddProject,
        SearchThreads,
        Settings,
        CancelPanel
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-shift-b", ToggleChanges, None),
        KeyBinding::new("ctrl-q", CloseWindow, None),
        KeyBinding::new("ctrl-n", NewThread, None),
        KeyBinding::new("ctrl-o", AddProject, None),
        KeyBinding::new("ctrl-shift-f", SearchThreads, None),
        KeyBinding::new("ctrl-,", Settings, None),
        KeyBinding::new("escape", CancelPanel, None),
    ]);
}

pub struct Workspace {
    focus: FocusHandle,
    sidebar: bool,
    review: bool,
    nav: Navigation,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            focus,
            sidebar: true,
            review: true,
            nav: Navigation::new(window, cx),
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        if !self.sidebar {
            self.cancel(window, cx);
        }
        cx.notify();
    }

    fn toggle_changes(&mut self, _: &ToggleChanges, _: &mut Window, cx: &mut Context<Self>) {
        self.review = !self.review;
        cx.notify();
    }

    fn title_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        TitleBar::new().h(px(40.)).child(
            h_flex()
                .size_full()
                .gap(px(8.))
                .pr(px(12.))
                .child(
                    Icon::default()
                        .data(include_bytes!("helm.svg"))
                        .size(px(18.))
                        .text_color(cx.theme().primary),
                )
                .child(
                    Button::new("sidebar")
                        .ghost()
                        .compact()
                        .icon(if self.sidebar {
                            IconName::PanelLeftClose
                        } else {
                            IconName::PanelLeftOpen
                        })
                        .tooltip("Toggle projects (Ctrl+B)")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ToggleSidebar), cx)
                        }),
                )
                .child(
                    Button::new("workspaces")
                        .ghost()
                        .compact()
                        .label(self.nav.current().name.clone())
                        .icon(IconName::ChevronsUpDown)
                        .tooltip("Switch workspace")
                        .on_click(
                            cx.listener(|this, _, w, cx| this.show(Panel::Workspaces, w, cx)),
                        ),
                )
                .child(div().w(px(1.)).h(px(16.)).bg(cx.theme().border))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(self.breadcrumb()),
                )
                .child(div().flex_1())
                .child(
                    Button::new("changes")
                        .compact()
                        .icon(IconName::PanelRight)
                        .label("Changes")
                        .tooltip("Toggle changes (Ctrl+Shift+B)")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ToggleChanges), cx)
                        }),
                ),
        )
    }

    fn panes(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = &cx.theme().colors;
        h_resizable("workspace")
            .child(
                resizable_panel()
                    .visible(self.sidebar)
                    .size(px(248.))
                    .fixed()
                    .size_range(px(180.)..px(420.))
                    .child(self.sidebar_view(cx)),
            )
            .child(
                resizable_panel().size_range(px(360.)..Pixels::MAX).child(
                    v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .child(
                            Icon::default()
                                .data(include_bytes!("helm.svg"))
                                .size(px(36.))
                                .text_color(colors.muted_foreground),
                        )
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::MEDIUM)
                                .max_w_full()
                                .truncate()
                                .child(
                                    self.nav
                                        .current()
                                        .thread()
                                        .map_or("No thread selected".to_owned(), |t| {
                                            t.title.clone()
                                        }),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(18.))
                                .text_color(colors.muted_foreground)
                                .child(shortcut("Add project", "Ctrl+O", cx))
                                .child(shortcut("New thread", "Ctrl+N", cx)),
                        ),
                ),
            )
            .child(
                resizable_panel()
                    .visible(self.review)
                    .size(px(400.))
                    .fixed()
                    .size_range(px(260.)..px(800.))
                    .child(side_panel(
                        "Changes",
                        if self.nav.current().project().is_some() {
                            "Git review coming soon"
                        } else {
                            "No repository selected"
                        },
                        cx,
                    )),
            )
    }
}

fn shortcut(label: &'static str, keys: &'static str, cx: &App) -> impl IntoElement {
    h_flex().gap(px(6.)).child(label).child(
        div()
            .font_family(theme::CODE)
            .text_size(px(11.))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(4.))
            .px(px(5.))
            .py(px(2.))
            .child(keys),
    )
}

fn side_panel(title: &'static str, empty: &'static str, cx: &App) -> impl IntoElement {
    v_flex()
        .size_full()
        .bg(cx.theme().sidebar)
        .child(
            h_flex()
                .h(px(36.))
                .px(px(12.))
                .border_b_1()
                .border_color(cx.theme().border)
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
        .child(
            div()
                .p(px(12.))
                .text_color(cx.theme().muted_foreground)
                .child(empty),
        )
}

fn status_bar(nav: &Navigation, cx: &App) -> impl IntoElement {
    h_flex()
        .flex_shrink_0()
        .h(px(24.))
        .px(px(12.))
        .gap(px(6.))
        .bg(cx.theme().sidebar)
        .border_t_1()
        .border_color(cx.theme().border)
        .text_color(cx.theme().muted_foreground)
        .text_size(px(12.))
        .child(Icon::new(IconName::Folder).size(px(13.)))
        .child(
            div().truncate().child(
                nav.current()
                    .project()
                    .map_or("No project".to_owned(), |p| p.path.display().to_string()),
            ),
        )
        .child(div().flex_1())
        .child("No active session")
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(|this, _: &NewThread, w, cx| this.new_thread(w, cx)))
            .on_action(cx.listener(|this, _: &AddProject, w, cx| this.show(Panel::Project, w, cx)))
            .on_action(cx.listener(|this, _: &Settings, w, cx| this.show(Panel::Settings, w, cx)))
            .on_action(cx.listener(|this, _: &SearchThreads, w, cx| this.search_threads(w, cx)))
            .on_action(cx.listener(|this, _: &CancelPanel, w, cx| this.cancel(w, cx)))
            .on_action(cx.listener(Self::toggle_changes))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(theme::UI)
            .text_size(px(13.))
            .child(self.title_bar(cx))
            .child(div().flex_1().min_h_0().child(self.panes(cx)))
            .child(status_bar(&self.nav, cx))
    }
}
