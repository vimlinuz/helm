use helm_core::git::worktrees::{self, Tree};
enum TreeAction {
    List,
    Create(String),
    Merge(Tree, Tree),
}
enum TreeResult {
    List(Vec<Tree>),
    Open(PathBuf),
    Merged,
}
use super::*;

mod threads;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use helm_core::navigation::{Activity, Workspace as Model};
use std::{collections::HashSet, path::PathBuf};
use threads::ThreadSelection;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Panel {
    Project,
    Trees(usize),
    Thread(usize),
    Workspaces,
    Settings,
    Agents,
}

pub(super) struct Navigation {
    selection: ThreadSelection,
    spaces: Vec<Model>,
    trees: Vec<Tree>,
    tree_busy: bool,
    confirm_tree: Option<usize>,
    active: usize,
    collapsed: HashSet<(usize, usize)>,
    search: Entity<InputState>,
    field: Entity<InputState>,
    pub(super) panel: Option<Panel>,
    error: Option<String>,
    show_times: bool,
    zoom_steps: i8,
    pub(super) font_delta: i8,
    light: bool,
    pub(super) opencode_model: String,
    pub(super) prefs: helm_core::ModelPreferences,
    guide: bool,
    request: usize,
    scroll: ScrollHandle,
}

// Append-only navigation keeps these indices stable for the window lifetime.
pub(super) type ThreadKey = (usize, usize, usize);

impl Navigation {
    fn active_turns(&self) -> Vec<ThreadKey> {
        let mut keys = vec![];
        for (s, space) in self.spaces.iter().enumerate() {
            for (p, project) in space.projects.iter().enumerate() {
                for (t, thread) in project.threads.iter().enumerate() {
                    if matches!(thread.activity, Activity::Running | Activity::Waiting) {
                        keys.push((s, p, t));
                    }
                }
            }
        }
        keys
    }
    pub(super) fn selected_thread(&self) -> Option<(ThreadKey, &helm_core::navigation::Thread)> {
        let model = self.current();
        let key = (
            self.active,
            model.active_project?,
            model.project()?.active_thread?,
        );
        Some((key, model.thread()?))
    }

    pub(super) fn show_times(&self) -> bool {
        self.show_times
    }

    pub(super) fn thread_mut(
        &mut self,
        (s, p, t): ThreadKey,
    ) -> &mut helm_core::navigation::Thread {
        &mut self.spaces[s].projects[p].threads[t]
    }

    pub(super) fn thread_at(
        &self,
        (space, project, thread): ThreadKey,
    ) -> &helm_core::navigation::Thread {
        &self.spaces[space].projects[project].threads[thread]
    }

    pub(super) fn new(
        session: helm_core::Session,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        // Refresh relative timestamps even when there is no input or agent traffic.
        cx.spawn(async |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
                if view
                    .update(cx, |this, cx| {
                        if this.sidebar && this.nav.show_times {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search threads…"));
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&search, window, |this, _, event, w, cx| match event {
            InputEvent::Change => {
                this.nav.scroll.set_offset(Point::default());
                cx.notify()
            }
            InputEvent::PressEnter { .. } => {
                if let Some((p, t)) = this
                    .nav
                    .matches(cx)
                    .iter()
                    .find_map(|(p, ts)| ts.first().map(|t| (*p, *t)))
                {
                    this.select_thread(p, t, w, cx);
                }
            }
            _ => {}
        })
        .detach();
        cx.subscribe_in(&field, window, |this, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(w, cx)
            }
        })
        .detach();
        Self {
            selection: Default::default(),
            spaces: session.spaces,
            trees: vec![],
            tree_busy: false,
            confirm_tree: None,
            active: session.active,
            collapsed: HashSet::new(),
            search,
            field,
            panel: None,
            error: None,
            show_times: session.show_times,
            zoom_steps: session.zoom_steps.clamp(-2, 3),
            font_delta: session.font_delta.clamp(-3, 9),
            light: session.light,
            prefs: session.picker,
            opencode_model: session.opencode_model,
            guide: false,
            request: 0,
            scroll: ScrollHandle::new(),
        }
    }
    pub(super) fn spaces(&self) -> &[Model] {
        &self.spaces
    }

    pub(super) fn current(&self) -> &Model {
        &self.spaces[self.active]
    }
    pub(super) fn directory(&self, key: ThreadKey) -> PathBuf {
        self.spaces[key.0].projects[key.1].path.clone()
    }
    fn current_mut(&mut self) -> &mut Model {
        &mut self.spaces[self.active]
    }
    fn matches(&self, cx: &App) -> Vec<(usize, Vec<usize>)> {
        self.current().matches(&self.search.read(cx).value())
    }
}

impl Workspace {
    pub(super) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.set_theme(!self.nav.light, cx);
    }

    pub(super) fn set_theme(&mut self, light: bool, cx: &mut Context<Self>) {
        if self.nav.light == light {
            return;
        }
        self.nav.light = light;
        theme::init(self.nav.light, self.nav.zoom_steps, cx);
        self.save_session();
        cx.refresh_windows();
        cx.notify();
    }
    pub(super) fn save_session(&self) {
        self.store.save(self.snapshot());
    }
    pub(super) fn snapshot(&self) -> helm_core::Session {
        let mut spaces = self.nav.spaces.clone();
        for project in spaces.iter_mut().flat_map(|s| &mut s.projects) {
            project.compact_snapshot();
        }
        helm_core::Session {
            spaces,
            active: self.nav.active,
            show_times: self.nav.show_times,
            zoom_steps: self.nav.zoom_steps,
            font_delta: self.nav.font_delta,
            light: self.nav.light,
            picker: self.nav.prefs.clone(),
            opencode_model: self.nav.opencode_model.clone(),
        }
    }
    pub(super) fn breadcrumb(&self) -> String {
        let current = self.nav.current();
        let Some(project) = current.project() else {
            return "Helm".into();
        };
        match current.thread() {
            Some(t) => format!("{} / {}", project.name(), t.title),
            None => project.name(),
        }
    }

    pub(super) fn show(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        self.expanded = false;
        self.sidebar = true;
        self.nav.request += 1;
        self.nav.selection.clear();
        self.nav.panel = Some(panel);
        self.nav.trees.clear();
        self.nav.tree_busy = false;
        self.nav.confirm_tree = None;
        if let Panel::Trees(p) = panel {
            self.tree_task(p, TreeAction::List, w, cx);
        }
        self.nav.scroll.set_offset(Point::default());
        self.nav.error = None;
        if !matches!(panel, Panel::Settings | Panel::Agents) {
            self.nav.field.update(cx, |input, cx| {
                input.set_value("", w, cx);
                input.focus(w, cx)
            });
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    pub(super) fn new_thread(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let panel = self
            .nav
            .current()
            .active_project
            .map_or(Panel::Project, Panel::Thread);
        self.show(panel, w, cx)
    }
    pub(super) fn search_threads(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.expanded = false;
        self.sidebar = true;
        self.nav.selection.clear();
        self.nav.panel = None;
        self.nav.search.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }
    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.nav.request += 1;
        self.nav.selection.clear();
        self.nav.panel = None;
        self.nav.error = None;
        self.nav
            .search
            .update(cx, |input, cx| input.set_value("", w, cx));
        w.focus(&self.focus, cx);
        cx.notify();
    }
    pub(super) fn switch_location(
        &mut self,
        space: usize,
        project: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.expanded = false;
        self.nav.active = space;
        if let Some(p) = project {
            self.nav.current_mut().activate_project(p);
            self.nav.collapsed.remove(&(space, p));
        }
        self.save_session();
        self.cancel(w, cx);
    }

    fn select_thread(&mut self, p: usize, t: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.nav.current_mut().select(p, t);
        self.save_session();
        self.nav.collapsed.remove(&(self.nav.active, p));
        self.cancel(w, cx);
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.finish_rename(w, cx) {
            return;
        }
        let value = self.nav.field.read(cx).value();
        let name = value.trim();
        match self.nav.panel {
            Some(Panel::Trees(p)) => {
                self.tree_task(p, TreeAction::Create(name.to_owned()), w, cx);
                return;
            }
            Some(Panel::Project) => {
                if name.is_empty() {
                    self.browse(w, cx);
                    return;
                }
                self.open_directory(PathBuf::from(name), w, cx);
                return;
            }
            Some(Panel::Thread(p)) => {
                self.nav.current_mut().create_thread(p, name);
                self.apply_model_defaults();
                self.save_session();
                self.nav.collapsed.remove(&(self.nav.active, p));
            }
            Some(Panel::Workspaces) => {
                if name.is_empty()
                    || name.chars().count() > 32
                    || self
                        .nav
                        .spaces
                        .iter()
                        .any(|ws| ws.name.eq_ignore_ascii_case(name))
                {
                    self.nav.error = Some("Enter a unique name (1–32 characters).".into());
                    cx.notify();
                    return;
                }
                self.nav.active = self.nav.spaces.len();
                self.nav.spaces.push(Model::new(name.into()));
                self.save_session();
            }
            _ => return,
        }
        self.cancel(w, cx);
    }

    fn browse(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        self.nav.request += 1;
        let id = self.nav.request;
        cx.spawn_in(w, async move |this, cx| {
            let result = paths.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.nav.request != id || this.nav.panel != Some(Panel::Project) {
                    return;
                }
                match result {
                    Ok(Ok(Some(mut paths))) => {
                        if let Some(path) = paths.pop() {
                            this.open_directory(path, w, cx)
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.nav.error =
                            Some("Folder picker unavailable. Enter a path instead.".into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn open_directory(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        self.nav.request += 1;
        let id = self.nav.request;
        let task = cx.background_executor().spawn(async move {
            let path = match (path.strip_prefix("~"), std::env::home_dir()) {
                (Ok(rest), Some(home)) => home.join(rest),
                _ => path,
            };
            path.canonicalize().and_then(|p| {
                if p.is_dir() {
                    Ok(p)
                } else {
                    Err(std::io::ErrorKind::NotADirectory.into())
                }
            })
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.nav.request != id || this.nav.panel != Some(Panel::Project) {
                    return;
                }
                match result {
                    Ok(path) => {
                        let p = this.nav.current_mut().open_project(path);
                        this.save_session();
                        this.nav.collapsed.remove(&(this.nav.active, p));
                        this.cancel(w, cx);
                    }
                    Err(e) => {
                        this.nav.error = Some(format!("Cannot open folder: {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    fn tree_task(&mut self, p: usize, action: TreeAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.tree_busy {
            return;
        }
        if let TreeAction::Merge(target, source) = &action
            && self.nav.active_turns().iter().any(|&(space, project, _)| {
                let path = &self.nav.spaces[space].projects[project].path;
                path.starts_with(&target.directory) || path.starts_with(&source.directory)
            })
        {
            self.nav.error =
                Some("Wait for agents in both worktrees to finish before merging.".into());
            cx.notify();
            return;
        }
        self.nav.tree_busy = true;
        self.nav.error = None;
        let request = self.nav.request;
        let dir = self.nav.current().projects[p].path.clone();
        let feedback = match &action {
            TreeAction::List => None,
            TreeAction::Create(_) => Some(("Worktree created", "Could not create worktree")),
            TreeAction::Merge(..) => Some(("Worktree merged", "Could not merge worktree")),
        };
        let task = cx.background_executor().spawn(async move {
            match action {
                TreeAction::List => worktrees::list(&dir).map(TreeResult::List),
                TreeAction::Create(branch) => {
                    worktrees::create(&dir, &branch).map(TreeResult::Open)
                }
                TreeAction::Merge(target, source) => {
                    worktrees::merge(&target, &source).map(|()| TreeResult::Merged)
                }
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            if let Some((success, failure)) = feedback {
                let toast = git_toast(result.is_ok(), success, failure);
                let _ = cx.update(|w, cx| w.push_notification(toast, cx));
            }
            let _ = this.update_in(cx, |this, w, cx| {
                if this.nav.request != request || this.nav.panel != Some(Panel::Trees(p)) {
                    return;
                }
                this.nav.tree_busy = false;
                match result {
                    Ok(TreeResult::List(list)) => this.nav.trees = list,
                    Ok(TreeResult::Open(path)) => this.switch_tree(path, w, cx),
                    Ok(TreeResult::Merged) => {
                        this.nav.current_mut().activate_project(p);
                        this.git_panel = None;
                        this.save_session();
                        this.cancel(w, cx);
                    }
                    Err(message) => this.nav.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn switch_tree(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let p = self.nav.current_mut().open_project(path);
        self.nav.collapsed.remove(&(self.nav.active, p));
        self.save_session();
        self.cancel(w, cx);
    }

    fn tree_rows(&self, p: usize, cx: &Context<Self>) -> impl IntoElement {
        let mut rows = v_flex()
            .id("trees")
            .max_h(px(188.))
            .overflow_y_scroll()
            .gap(px(4.));
        if self.nav.tree_busy {
            return rows.child("Working…");
        }
        let Some(target) = self.nav.trees.first() else {
            return rows;
        };
        rows = rows.child(format!(
            "Target · {}",
            if target.branch.is_empty() {
                "detached"
            } else {
                &target.branch
            }
        ));
        for (i, source) in self.nav.trees.iter().enumerate().skip(1) {
            let dir = source.directory.clone();
            let label = if source.branch.is_empty() {
                dir.display().to_string()
            } else {
                source.branch.clone()
            };
            let confirm = self.nav.confirm_tree == Some(i);
            let target = target.clone();
            let source = source.clone();
            rows = rows.child(
                v_flex()
                    .gap(px(3.))
                    .child(
                        Button::new(("open-tree", i))
                            .compact()
                            .ghost()
                            .label(label)
                            .tooltip(dir.display().to_string())
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.switch_tree(dir.clone(), w, cx)),
                            ),
                    )
                    .when(
                        !target.branch.is_empty()
                            && !source.head.is_empty()
                            && target.head != source.head,
                        |r| {
                            r.child(
                                Button::new(("merge-tree", i))
                                    .compact()
                                    .label(if confirm {
                                        format!("Confirm → {}", target.branch)
                                    } else {
                                        format!("Fast-forward · {:.8}", source.head)
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if confirm {
                                            s.nav.confirm_tree = None;
                                            s.tree_task(
                                                p,
                                                TreeAction::Merge(target.clone(), source.clone()),
                                                w,
                                                cx,
                                            );
                                        } else {
                                            s.nav.confirm_tree = Some(i);
                                            cx.notify();
                                        }
                                    })),
                            )
                        },
                    ),
            );
        }
        rows
    }
    pub(super) fn agents_button(&self, cx: &Context<Self>) -> Button {
        let active = self.nav.active_turns();
        let approvals = active
            .iter()
            .filter(|key| self.nav.thread_at(**key).activity == Activity::Waiting)
            .count();
        let label = if approvals > 0 {
            format!("Agents · {} waiting", approvals)
        } else {
            format!("Agents · {}", active.len())
        };
        Button::new("active-turns")
            .compact()
            .label(label)
            .tooltip("Running agents across all workspaces")
            .on_click(cx.listener(|this, _, w, cx| this.show(Panel::Agents, w, cx)))
    }

    pub(super) fn project_busy(&self, key: ThreadKey) -> bool {
        let path = &self.nav.spaces[key.0].projects[key.1].path;
        self.nav
            .active_turns()
            .into_iter()
            .any(|other| other != key && self.nav.spaces[other.0].projects[other.1].path == *path)
    }

    pub(super) fn default_picker(&self, open: bool, cx: &Context<Self>) -> impl IntoElement {
        use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
        let current = if open {
            self.nav.opencode_model.clone()
        } else {
            self.nav.prefs.codex_model.clone()
        };
        let owner = cx.weak_entity();
        let label = if current.is_empty() {
            "Provider default".to_owned()
        } else {
            current.clone()
        };
        Button::new(if open {
            "opencode-model"
        } else {
            "codex-model"
        })
        .compact()
        .tooltip(label.clone())
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap(px(4.))
                .child(div().flex_1().truncate().child(label))
                .child(Icon::new(IconName::ChevronDown).size(px(14.))),
        )
        .dropdown_menu(move |mut menu, _, cx| {
            let Some(workspace) = owner.upgrade() else {
                return menu;
            };
            let health = &workspace.read(cx).health[usize::from(open)];
            menu = menu.scrollable(true).max_h(px(340.));
            let ids = health
                .iter()
                .flat_map(|h| &h.models)
                .filter(|m| !m.disabled)
                .map(|model| model.id.as_str());
            for id in std::iter::once("").chain(ids) {
                let owner = owner.clone();
                let label = if id.is_empty() {
                    "Provider default"
                } else {
                    id
                };
                let value = id.to_owned();
                menu = menu.item(
                    PopupMenuItem::new(label.to_owned())
                        .checked(current == id)
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if open {
                                    this.nav.opencode_model.clone_from(&value);
                                } else {
                                    this.nav.prefs.codex_model.clone_from(&value);
                                    this.nav.prefs.codex_effort = None;
                                }
                                this.save_session();
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        })
    }

    pub(super) fn adjust_zoom(&mut self, step: i8, cx: &mut Context<Self>) {
        self.nav.zoom_steps = if step == 0 {
            0
        } else {
            (self.nav.zoom_steps + step).clamp(-2, 3)
        };
        theme::set_zoom(self.nav.zoom_steps, cx);
        self.refresh_sizes(cx);
        cx.refresh_windows();
    }

    fn adjust_font(&mut self, step: i8, cx: &mut Context<Self>) {
        self.nav.font_delta = if step == 0 {
            0
        } else {
            (self.nav.font_delta + step).clamp(-3, 9)
        };
        self.refresh_sizes(cx);
    }

    fn refresh_sizes(&self, cx: &mut Context<Self>) {
        for view in self.transcripts.values() {
            view.scroller.update(cx, |s, cx| s.remeasure(cx));
        }
        self.save_session();
        cx.notify();
    }

    fn size_control(
        id: &'static str,
        label: &'static str,
        value: String,
        adjust: fn(&mut Self, i8, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Div {
        h_flex()
            .gap(px(4.))
            .child(div().flex_1().child(label))
            .children(
                [(-1, "−".to_owned()), (0, value), (1, "+".to_owned())]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (step, text))| {
                        Button::new((id, i))
                            .compact()
                            .label(text)
                            .tooltip(format!("{} {label}", ["Decrease", "Reset", "Increase"][i]))
                            .on_click(cx.listener(move |s, _, _, cx| adjust(s, step, cx)))
                    }),
            )
    }

    fn panel(&self, panel: Panel, cx: &Context<Self>) -> impl IntoElement {
        let title = match panel {
            Panel::Project => "Add project".into(),
            Panel::Trees(p) => format!("Trees · {}", self.nav.current().projects[p].name()),
            Panel::Thread(i) => format!("New thread · {}", self.nav.current().projects[i].name()),
            Panel::Workspaces => "Workspaces".into(),
            Panel::Settings => "Settings".into(),
            Panel::Agents => "Active agents".into(),
        };
        let mut content = v_flex()
            .gap(px(8.))
            .p(px(8.))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .justify_between()
                    .child(div().flex_1().truncate().child(title))
                    .child(
                        close_button("dismiss", cx)
                            .tooltip("Close (Esc)")
                            .on_click(cx.listener(|s, _, w, cx| s.cancel(w, cx))),
                    ),
            );
        if panel == Panel::Agents {
            let active = self.nav.active_turns();
            if active.is_empty() {
                return content.child(div().text_color(cx.theme().muted_foreground).child("No running agents. Send prompts from separate projects or worktrees to run them in parallel."));
            }
            for (i, key) in active.into_iter().enumerate() {
                let thread = self.nav.thread_at(key);
                let space = &self.nav.spaces[key.0];
                let project = &space.projects[key.1];
                let waiting = thread.activity == Activity::Waiting;
                content = content.child(
                    v_flex()
                        .gap(px(4.))
                        .p(px(6.))
                        .rounded(theme::CONTROL_RADIUS)
                        .bg(cx.theme().muted)
                        .child(div().truncate().child(thread.title.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{} / {}", space.name, project.name())),
                        )
                        .child(
                            div()
                                .text_color(if waiting {
                                    cx.theme().warning
                                } else {
                                    cx.theme().primary
                                })
                                .child(format!("{:?} · {:?}", thread.provider, thread.activity)),
                        )
                        .child(
                            h_flex()
                                .gap(px(5.))
                                .child(
                                    Button::new(("open-agent", i))
                                        .compact()
                                        .label(if waiting { "Review" } else { "Open" })
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.switch_thread(key, w, cx);
                                        })),
                                )
                                .child(
                                    Button::new(("stop-agent", i))
                                        .compact()
                                        .label("Stop")
                                        .on_click(
                                            cx.listener(move |s, _, _, cx| s.stop_agent(key, cx)),
                                        ),
                                ),
                        ),
                );
            }
            return content;
        }
        if panel == Panel::Settings {
            content = content.child(
                Button::new("theme")
                    .compact()
                    .label(if self.nav.light {
                        "Use dark theme"
                    } else {
                        "Use light theme"
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_theme(cx))),
            );
            return content
                .child(Self::size_control(
                    "zoom",
                    "UI zoom",
                    format!("{}%", 100 + 10 * i16::from(self.nav.zoom_steps)),
                    Self::adjust_zoom,
                    cx,
                ))
                .child(Self::size_control(
                    "font",
                    "Chat font",
                    format!("{} px", 15 + self.nav.font_delta),
                    Self::adjust_font,
                    cx,
                ))
                .child(
                    Button::new("times")
                        .compact()
                        .label(if self.nav.show_times {
                            "Hide timestamps"
                        } else {
                            "Show timestamps"
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.nav.show_times = !s.nav.show_times;
                            s.save_session();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child("Workspace data is saved locally."),
                )
                .child(
                    Button::new("shortcut-guide")
                        .compact()
                        .ghost()
                        .label(if self.nav.guide {
                            "Hide shortcuts"
                        } else {
                            "Keyboard shortcuts"
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.nav.guide = !s.nav.guide;
                            cx.notify();
                        })),
                )
                .when(self.nav.guide, |mut col| {
                    for (label, keys) in [
                        ("Commands", "Ctrl+K"),
                        ("Project", "Ctrl+O"),
                        ("Thread", "Ctrl+N"),
                        ("Search threads", "Ctrl+Shift+F"),
                        ("Find in conversation", "Ctrl+F"),
                        ("Quote selected text", "Ctrl+Shift+R"),
                        ("External editor", "Ctrl+Shift+E"),
                        ("Zoom in / out", "Ctrl+= / Ctrl+-"),
                        ("Reset zoom", "Ctrl+0"),
                        ("Agents", "Ctrl+Shift+A"),
                        ("Worktrees", "Ctrl+Shift+W"),
                        ("Terminal", "Ctrl+`"),
                        ("Projects", "Ctrl+B"),
                        ("Changes", "Ctrl+Shift+B"),
                        ("Theme", "Ctrl+Shift+L"),
                        ("Settings", "Ctrl+,"),
                        ("Close panel", "Esc"),
                        ("Quit", "Ctrl+Q"),
                    ] {
                        col = col.child(
                            h_flex().justify_between().child(label).child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .font_family(theme::CODE)
                                    .text_size(theme::scaled(12.))
                                    .child(keys),
                            ),
                        );
                    }
                    col
                });
        }
        if panel == Panel::Workspaces {
            for (i, space) in self.nav.spaces.iter().enumerate() {
                content = content.child(
                    Button::new(("space", i))
                        .ghost()
                        .compact()
                        .label({
                            let n: usize = space.projects.iter().map(|p| p.unread_count()).sum();
                            if n == 0 {
                                space.name.clone()
                            } else {
                                format!("{} · {n} unread", space.name)
                            }
                        })
                        .when(i == self.nav.active, |b| b.icon(IconName::Check))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.switch_location(i, None, w, cx);
                        })),
                );
            }
        }
        let (hint, action) = match panel {
            Panel::Trees(p) => {
                content = content.child(self.tree_rows(p, cx));
                ("New branch from HEAD", "Create worktree")
            }
            Panel::Project => {
                for (i, project) in self.nav.current().recent_projects().enumerate() {
                    if i == 0 {
                        content = content.child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child("Recent projects"),
                        );
                    }
                    let path = project.path.clone();
                    let label = path.display().to_string();
                    content = content.child(
                        Button::new(("recent-project", i))
                            .compact()
                            .ghost()
                            .tooltip(label.clone())
                            .accessibility_label(label.clone())
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.open_directory(path.clone(), w, cx)
                            })),
                    );
                }
                ("Folder path", "Open")
            }
            Panel::Thread(_) => ("Thread title (optional)", "Create"),
            _ => ("New workspace name", "Create"),
        };
        content
            .child(div().text_color(cx.theme().muted_foreground).child(hint))
            .child(Input::new(&self.nav.field))
            .when_some(self.nav.error.clone(), |d, error| {
                d.child(div().text_color(cx.theme().danger).child(error))
            })
            .child(
                h_flex()
                    .gap(px(6.))
                    .when(panel == Panel::Project, |d| {
                        d.child(
                            Button::new("browse")
                                .compact()
                                .label("Browse…")
                                .on_click(cx.listener(|s, _, w, cx| s.browse(w, cx))),
                        )
                    })
                    .child(
                        Button::new("submit")
                            .primary()
                            .compact()
                            .label(action)
                            .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx))),
                    ),
            )
    }

    fn project_rows(&self, cx: &Context<Self>) -> impl IntoElement {
        let nav = &self.nav;
        let model = nav.current();
        let filtering = !nav.search.read(cx).value().trim().is_empty();
        let matches = nav.matches(cx);
        let c = &cx.theme().colors;
        let mut rows = v_flex().gap(px(3.)).p(px(8.));
        if matches.is_empty() {
            rows = rows.child(
                div()
                    .p(px(6.))
                    .text_color(c.muted_foreground)
                    .child(if filtering {
                        "No matching threads. Try another name or clear the search."
                    } else {
                        "Add a project to start a thread."
                    }),
            );
        }
        for (p, hits) in matches {
            let project = &model.projects[p];
            let unread = project.unread_count();
            let expanded = filtering || !nav.collapsed.contains(&(nav.active, p));
            let active = model.active_project == Some(p);
            let duplicate = model
                .projects
                .iter()
                .filter(|other| other.path.file_name() == project.path.file_name())
                .count()
                > 1;
            let name = if duplicate {
                project.path.display().to_string()
            } else {
                project.name()
            };
            rows = rows.child(
                h_flex()
                    .h(px(32.))
                    .gap(px(4.))
                    .child(
                        h_flex()
                            .id(("project", p))
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .cursor_pointer()
                            .rounded(theme::CONTROL_RADIUS)
                            .hover(|s| s.bg(c.accent))
                            .child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(px(13.)),
                            )
                            .child(
                                Icon::new(if expanded {
                                    IconName::FolderOpen
                                } else {
                                    IconName::Folder
                                })
                                .size(px(15.)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(active, |d| d.text_color(c.primary))
                                    .child(name),
                            )
                            .when(unread > 0, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .px(px(6.))
                                        .bg(c.primary.opacity(0.15))
                                        .text_color(c.primary)
                                        .text_size(theme::scaled(11.))
                                        .child(unread.to_string()),
                                )
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.nav.current_mut().activate_project(p);
                                s.save_session();
                                let key = (s.nav.active, p);
                                if !s.nav.collapsed.remove(&key) && active && !filtering {
                                    s.nav.collapsed.insert(key);
                                }
                                w.focus(&s.focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("trees", p))
                            .compact()
                            .ghost()
                            .label("Trees")
                            .tooltip("Manage Git worktrees")
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.show(Panel::Trees(p), w, cx)),
                            ),
                    )
                    .child(
                        Button::new(("new", p))
                            .compact()
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip("New thread in this project")
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.show(Panel::Thread(p), w, cx)),
                            ),
                    ),
            );
            if !expanded {
                continue;
            }
            rows = rows.children(self.thread_rows(p, &hits, filtering, cx));
        }
        rows
    }

    pub(super) fn sidebar_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let c = &cx.theme().colors;
        v_flex()
            .size_full()
            .bg(c.sidebar)
            .when(!self.nav.selection.keys.is_empty(), |d| {
                d.child(self.selection_bar(cx))
            })
            .when(self.nav.selection.keys.is_empty(), |d| {
                d.child(
                    v_flex()
                        .p(px(8.))
                        .gap(px(8.))
                        .border_b_1()
                        .border_color(c.border)
                        .child(
                            Button::new("new-thread")
                                .accessibility_label("New thread")
                                .child(sidebar_label(IconName::Plus, "New thread", "Ctrl+N", cx))
                                .compact()
                                .tooltip("New thread (Ctrl+N)")
                                .on_click(cx.listener(|s, _, w, cx| s.new_thread(w, cx))),
                        )
                        .child(
                            Input::new(&self.nav.search)
                                .prefix(IconName::Search)
                                .cleanable(true),
                        ),
                )
            })
            .child(
                div()
                    .id("navigation")
                    .track_scroll(&self.nav.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when_some(self.nav.panel, |d, panel| d.child(self.panel(panel, cx)))
                    .child(self.project_rows(cx)),
            )
            .child(
                v_flex()
                    .p(px(8.))
                    .gap(px(4.))
                    .border_t_1()
                    .border_color(c.border)
                    .child(
                        Button::new("add-project")
                            .ghost()
                            .compact()
                            .accessibility_label("Add project")
                            .child(sidebar_label(IconName::Folder, "Add project", "", cx))
                            .tooltip("Open folder (Ctrl+O)")
                            .on_click(cx.listener(|s, _, w, cx| s.show(Panel::Project, w, cx))),
                    )
                    .child(
                        Button::new("settings")
                            .ghost()
                            .compact()
                            .accessibility_label("Settings")
                            .child(sidebar_label(IconName::Settings, "Settings", "Ctrl+,", cx))
                            .tooltip("Settings (Ctrl+,)")
                            .on_click(cx.listener(|s, _, w, cx| s.show(Panel::Settings, w, cx))),
                    ),
            )
    }
}

fn age(seconds: u64) -> String {
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

fn sidebar_label(
    icon: IconName,
    label: &'static str,
    key: &'static str,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .gap(px(6.))
        .child(Icon::new(icon).size(px(15.)))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(
            div()
                .font_family(theme::CODE)
                .text_size(theme::scaled(11.))
                .text_color(cx.theme().muted_foreground)
                .child(key),
        )
}
