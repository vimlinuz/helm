mod composer;
mod editor;
mod palette;
mod picker;
mod review;
mod sidebar;
mod terminal;
mod transcript;
use crate::theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, TitleBar, WindowExt,
        button::{Button, ButtonVariants},
        h_flex, h_resizable, resizable_panel, v_flex,
    },
    *,
};
use sidebar::{Navigation, Panel};

actions!(
    helm,
    [
        QuoteSelection,
        OpenPalette,
        PickModel,
        ToggleSidebar,
        ToggleTerminal,
        ToggleTheme,
        ActiveAgents,
        ProjectTrees,
        ToggleChanges,
        ExpandReview,
        CloseWindow,
        NewThread,
        ImportConversations,
        RenameThread,
        AddProject,
        SearchThreads,
        FindConversation,
        OpenTimeline,
        OpenEditor,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        Settings,
        CancelPanel
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-r", QuoteSelection, None),
        KeyBinding::new("ctrl-k", OpenPalette, None),
        KeyBinding::new("ctrl-m", PickModel, None),
        KeyBinding::new("ctrl-shift-l", ToggleTheme, None),
        KeyBinding::new("ctrl-shift-a", ActiveAgents, None),
        KeyBinding::new("ctrl-shift-w", ProjectTrees, None),
        KeyBinding::new("ctrl-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("ctrl-shift-b", ToggleChanges, None),
        KeyBinding::new("ctrl-q", CloseWindow, None),
        KeyBinding::new("f2", RenameThread, None),
        KeyBinding::new("ctrl-n", NewThread, None),
        KeyBinding::new("ctrl-o", AddProject, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ResetZoom, None),
        KeyBinding::new("ctrl-shift-e", OpenEditor, None),
        KeyBinding::new("ctrl-f", FindConversation, None),
        KeyBinding::new("ctrl-shift-f", SearchThreads, None),
        KeyBinding::new("ctrl-,", Settings, None),
        KeyBinding::new("escape", CancelPanel, None),
    ]);
}

pub struct Workspace {
    focus: FocusHandle,
    recent_commands: palette::RecentCommands,
    command_terms: std::collections::HashMap<std::path::PathBuf, Entity<terminal::Terminal>>,
    shells: std::collections::HashMap<std::path::PathBuf, Entity<terminal::Terminal>>,
    terminal_open: bool,
    sidebar: bool,
    review: bool,
    expanded: bool,
    git_panel: Option<Entity<review::Review>>,
    nav: Navigation,
    store: Box<dyn helm_core::SessionStore>,
    agents: Box<dyn helm_core::provider::Provider>,
    health: [Option<helm_core::provider::Health>; 2],
    probes: Vec<Task<()>>,
    picker: Option<picker::Picker>,
    transcripts: transcript::Transcripts,
}

impl Workspace {
    pub fn new(
        session: helm_core::Session,
        store: Box<dyn helm_core::SessionStore>,
        agents: Box<dyn helm_core::provider::Provider>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut workspace = Self {
            focus,
            recent_commands: Default::default(),
            command_terms: Default::default(),
            shells: Default::default(),
            terminal_open: false,
            sidebar: true,
            review: true,
            expanded: false,
            git_panel: None,
            nav: Navigation::new(session, window, cx),
            store,
            agents,
            health: [None, None],
            probes: Vec::new(),
            picker: None,
            transcripts: Default::default(),
        };
        workspace.refresh_health(cx);
        workspace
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
        self.expanded = false;
        cx.notify();
    }

    fn title_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        TitleBar::new().h(px(40.)).child(
            h_flex()
                .size_full()
                .gap(px(8.))
                .pr(px(12.))
                .child(
                    img(ImageSource::Resource(Resource::Path(
                        std::path::PathBuf::from(concat!(
                            env!("CARGO_MANIFEST_DIR"),
                            "/src/helm.png"
                        ))
                        .into(),
                    )))
                    .size(px(18.)),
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
                .when(self.nav.current().project().is_some(), |bar| {
                    bar.child(
                        Button::new("open-editor")
                            .compact()
                            .ghost()
                            .icon(gpui_kit::assets::IconName::ExternalLink)
                            .accessibility_label("Open project in editor")
                            .tooltip("Open project in editor (Ctrl+Shift+E)")
                            .on_click(cx.listener(|s, _, w, cx| s.open_editor(w, cx))),
                    )
                })
                .child(self.agents_button(cx))
                .child(
                    Button::new("terminal")
                        .compact()
                        .label("Terminal")
                        .tooltip("Toggle terminal (Ctrl+`)")
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(ToggleTerminal), cx)),
                )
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

    fn panes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.nav.panel == Some(Panel::Settings) {
            return h_flex()
                .size_full()
                .child(div().w(px(248.)).h_full().child(self.sidebar_view(cx)))
                .child(self.provider_settings(cx))
                .into_any_element();
        }
        let panel = self.review_panel(window, cx);
        if self.expanded && self.review {
            return panel;
        }
        let center = self.conversation(window, cx);
        split_panels("workspace")
            .child(
                resizable_panel()
                    .visible(self.sidebar)
                    .size(px(248.))
                    .fixed()
                    .size_range(px(180.)..px(420.))
                    .child(self.sidebar_view(cx)),
            )
            .child(
                resizable_panel()
                    .size_range(px(360.)..Pixels::MAX)
                    .child(center),
            )
            .child(
                resizable_panel()
                    .visible(self.review)
                    .size(px(400.))
                    .fixed()
                    .size_range(px(260.)..px(800.))
                    .child(panel),
            )
            .into_any_element()
    }
}

// Keep panel geometry locked to the pointer. Ease only the divider highlight.
fn split_panels(id: &'static str) -> gpui_kit::base::ResizablePanelGroup {
    use gpui_kit::base::{ResizeHandleState, Transition, transition};
    h_resizable(id).with_handle_appearance(std::rc::Rc::new(|handle, window, cx| {
        let target = match handle.state() {
            ResizeHandleState::Idle => 0.0_f32,
            ResizeHandleState::Hovered => 0.45,
            ResizeHandleState::Pressed | ResizeHandleState::Dragging => 1.,
        };
        let active = transition(
            "divider-highlight",
            target,
            Transition::new(std::time::Duration::from_millis(135)),
            window,
            cx,
        );
        Some(
            div()
                .relative()
                .flex_none()
                .w(px(1.))
                .h_full()
                .bg(cx.theme().border)
                .child(
                    div()
                        .absolute()
                        .left(px(-1.))
                        .w(px(3.))
                        .h_full()
                        .bg(cx.theme().primary.opacity(active * 0.72)),
                )
                .into_any_element(),
        )
    }))
}

fn shortcut(label: &'static str, keys: &'static str, cx: &App) -> impl IntoElement {
    h_flex().gap(px(6.)).child(label).child(
        div()
            .font_family(theme::CODE)
            .text_size(theme::scaled(11.))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(theme::BADGE_RADIUS)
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

fn status_bar(workspace: &Workspace, cx: &App) -> impl IntoElement {
    let nav = &workspace.nav;
    h_flex()
        .flex_shrink_0()
        .h(px(24.))
        .px(px(12.))
        .gap(px(6.))
        .bg(cx.theme().sidebar)
        .border_t_1()
        .border_color(cx.theme().border)
        .text_color(cx.theme().muted_foreground)
        .text_size(theme::scaled(12.))
        .child(Icon::new(IconName::Folder).size(px(13.)))
        .child(
            div().truncate().child(
                nav.current()
                    .project()
                    .map_or("No project".to_owned(), |p| p.path.display().to_string()),
            ),
        )
        .child(div().flex_1())
        .child(if workspace.store.failed() {
            "Session could not be saved"
        } else {
            workspace.session_label()
        })
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .track_focus(&self.focus)
            .on_action(cx.listener(|s, _: &OpenPalette, w, cx| s.open_palette(w, cx)))
            .on_action(cx.listener(|s, _: &PickModel, w, cx| s.toggle_picker(w, cx)))
            .on_action(cx.listener(|s, _: &ZoomIn, _, cx| s.adjust_zoom(1, cx)))
            .on_action(cx.listener(|s, _: &ZoomOut, _, cx| s.adjust_zoom(-1, cx)))
            .on_action(cx.listener(|s, _: &ResetZoom, _, cx| s.adjust_zoom(0, cx)))
            .on_action(cx.listener(|s, _: &OpenEditor, w, cx| s.open_editor(w, cx)))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| this.toggle_theme(cx)))
            .on_action(cx.listener(|this, _: &ActiveAgents, w, cx| this.show(Panel::Agents, w, cx)))
            .on_action(cx.listener(|this, _: &ProjectTrees, w, cx| {
                let panel = this
                    .nav
                    .current()
                    .active_project
                    .map_or(Panel::Project, Panel::Trees);
                this.show(panel, w, cx);
            }))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(|this, _: &RenameThread, w, cx| {
                if let Some((key, _)) = this.nav.selected_thread() {
                    this.rename_thread(key, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewThread, w, cx| this.new_thread(w, cx)))
            .on_action(
                cx.listener(|this, _: &ImportConversations, w, cx| {
                    this.import_conversations(w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &AddProject, w, cx| this.show(Panel::Project, w, cx)))
            .on_action(cx.listener(|this, _: &Settings, w, cx| this.show(Panel::Settings, w, cx)))
            .on_action(cx.listener(|this, _: &QuoteSelection, w, cx| this.quote_selection(w, cx)))
            .on_action(cx.listener(|this, _: &OpenTimeline, w, cx| this.open_timeline(w, cx)))
            .on_action(cx.listener(|this, _: &FindConversation, w, cx| this.open_find(w, cx)))
            .on_action(cx.listener(|this, _: &SearchThreads, w, cx| this.search_threads(w, cx)))
            .on_action(cx.listener(|this, _: &CancelPanel, w, cx| this.cancel(w, cx)))
            .on_action(cx.listener(Self::toggle_changes))
            .on_action(cx.listener(|this, _: &ExpandReview, _, cx| {
                this.expanded = !this.expanded;
                cx.notify();
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(theme::UI)
            .text_size(theme::scaled(13.))
            .child(self.title_bar(cx))
            .child(div().flex_1().min_h_0().child(self.panes(window, cx)))
            .when_some(self.terminal_panel(window, cx), |root, panel| {
                root.child(panel)
            })
            .child(status_bar(self, cx))
    }
}

fn git_toast(
    ok: bool,
    success: &'static str,
    failure: &'static str,
) -> gpui_kit::component::notification::Notification {
    use gpui_kit::component::notification::Notification;
    if ok {
        Notification::success(success)
    } else {
        Notification::error(failure)
    }
}

fn close_button(id: &'static str, cx: &App) -> Button {
    use gpui_kit::component::button::ButtonCustomVariant;
    let c = &cx.theme().colors;
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(c.muted)
                .foreground(c.muted_foreground)
                .hover(c.accent)
                .hover_foreground(c.foreground)
                .active(c.sidebar),
        )
        .bg(c.muted)
        .size(px(32.))
        .rounded(theme::CONTROL_RADIUS)
        .border_1()
        .border_color(c.border)
        .icon(Icon::new(IconName::Close).size(px(14.)))
}

impl Workspace {
    fn refresh_health(&mut self, cx: &mut Context<Self>) {
        use helm_core::ProviderKind;
        self.health = [None, None];
        self.probes = [ProviderKind::Codex, ProviderKind::OpenCode]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| {
                let rx = self.agents.health(kind);
                cx.spawn(async move |this, cx| {
                    let health = rx.await.unwrap_or(helm_core::provider::Health {
                        models: vec![],
                        version: None,
                        ready: false,
                        status: "Check interrupted",
                    });
                    let _ = this.update(cx, |this, cx| {
                        this.health[i] = Some(health);
                        cx.notify();
                    });
                })
            })
            .collect();
        cx.notify();
    }
}
