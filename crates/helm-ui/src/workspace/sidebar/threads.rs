use super::*;
use gpui_kit::{
    assets::IconName as Glyph,
    component::{
        Disableable, WindowExt,
        menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    },
};
use helm_core::navigation::Thread;
mod actions;
mod dialogs;
use actions::Command;

#[derive(Default)]
pub(super) struct ThreadSelection {
    pub(super) keys: Vec<ThreadKey>,
    anchor: Option<ThreadKey>,
    rename: Option<ThreadKey>,
    archived: HashSet<(usize, usize)>,
}
impl ThreadSelection {
    pub(super) fn clear(&mut self) {
        self.keys.clear();
        self.anchor = None;
        self.rename = None;
    }
}

impl Workspace {
    pub(in crate::workspace) fn switch_thread(
        &mut self,
        key: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.thread_at(key).removed {
            return;
        }
        self.expanded = false;
        self.nav.active = key.0;
        if self.nav.thread_at(key).archived {
            self.nav.selection.archived.insert((key.0, key.1));
        }
        self.select_thread(key.1, key.2, w, cx);
    }

    fn busy_thread(&self, k: ThreadKey) -> bool {
        matches!(self.activity(k), Activity::Running | Activity::Waiting)
    }
    pub(in crate::workspace) fn rename_thread(
        &mut self,
        k: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar = true;
        self.expanded = false;
        self.nav.panel = None;
        self.nav.selection.clear();
        self.nav.selection.rename = Some(k);
        self.nav.collapsed.remove(&(k.0, k.1));
        if self.nav.thread_at(k).archived {
            self.nav.selection.archived.insert((k.0, k.1));
        }
        if !self
            .nav
            .matches(cx)
            .iter()
            .any(|(p, ts)| *p == k.1 && ts.contains(&k.2))
        {
            self.nav.search.update(cx, |s, cx| s.set_value("", w, cx));
        }
        let title = self.nav.thread_at(k).title.clone();
        self.nav.field.update(cx, |s, cx| {
            s.set_value(title, w, cx);
            s.focus(w, cx);
            s.select_all(w, cx)
        });
        cx.notify();
    }
    pub(super) fn finish_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(k) = self.nav.selection.rename else {
            return false;
        };
        let title = self.nav.field.read(cx).value();
        if !title.trim().is_empty() {
            self.nav.thread_mut(k).title = title.trim().into();
            self.save_session();
            self.nav.selection.rename = None;
            w.focus(&self.focus, cx);
            cx.notify();
        }
        true
    }
    fn click_thread(
        &mut self,
        k: ThreadKey,
        e: &ClickEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = e.modifiers();
        let anchor = self
            .nav
            .selection
            .anchor
            .or_else(|| self.nav.selected_thread().map(|(k, _)| k));
        if mods.shift {
            let mut visible = Vec::new();
            for (p, hits) in self.nav.matches(cx) {
                let filtering = !self.nav.search.read(cx).value().is_empty();
                if !filtering && self.nav.collapsed.contains(&(k.0, p)) {
                    continue;
                }
                for t in hits {
                    if filtering
                        || !self.nav.thread_at((k.0, p, t)).archived
                        || self.nav.selection.archived.contains(&(k.0, p))
                    {
                        visible.push((k.0, p, t));
                    }
                }
            }
            if let Some(end) = visible.iter().position(|x| *x == k) {
                let start = visible
                    .iter()
                    .position(|x| Some(*x) == anchor)
                    .unwrap_or(end);
                self.nav.selection.keys = visible[start.min(end)..=start.max(end)].to_vec();
                self.nav.selection.anchor = Some(visible[start]);
            }
        } else if mods.control {
            let keys = &mut self.nav.selection.keys;
            if keys.contains(&k) {
                keys.retain(|x| *x != k)
            } else {
                keys.push(k)
            }
            self.nav.selection.anchor = Some(k);
        } else if e.click_count() == 2 {
            self.rename_thread(k, w, cx);
            return;
        } else {
            self.select_thread(k.1, k.2, w, cx);
            return;
        }
        self.nav.selection.rename = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }
    pub(super) fn thread_rows(
        &self,
        p: usize,
        hits: &[usize],
        filtering: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let s = self.nav.active;
        let project = &self.nav.current().projects[p];
        let c = &cx.theme().colors;
        let pinned = hits
            .iter()
            .filter(|&&i| project.threads[i].pinned && !project.threads[i].archived)
            .count();
        let archived = hits
            .iter()
            .filter(|&&i| project.threads[i].archived)
            .count();
        let open = filtering || self.nav.selection.archived.contains(&(s, p));
        for (index, &t) in hits.iter().enumerate() {
            let k = (s, p, t);
            let thread = &project.threads[t];
            if index == 0 && pinned > 0 {
                rows.push(
                    div()
                        .ml(px(16.))
                        .py(px(4.))
                        .child(theme::section_label(format!("Pinned   {pinned}"), cx))
                        .into_any_element(),
                );
            }
            if index == hits.len() - archived {
                rows.push(
                    Button::new(("archive-list", p))
                        .ghost()
                        .compact()
                        .icon(if open {
                            Glyph::ChevronDown
                        } else {
                            Glyph::ChevronRight
                        })
                        .label(format!("Archived   {archived}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.nav.selection.archived.remove(&(s, p)) {
                                this.nav.selection.archived.insert((s, p));
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                if !open {
                    break;
                }
            }
            let selected =
                self.nav.current().active_project == Some(p) && project.active_thread == Some(t);
            let multi = self.nav.selection.keys.contains(&k);
            let (mark, color) = if multi {
                (Glyph::SquareCheck, c.primary)
            } else if thread.archived {
                (Glyph::Archive, c.muted_foreground)
            } else {
                match self.activity(k) {
                    Activity::Running => (Glyph::CircleDot, c.primary),
                    Activity::Waiting => (Glyph::Diamond, c.warning),
                    Activity::Failed => (Glyph::CircleAlert, c.danger),
                    Activity::Completed => (Glyph::Check, c.success),
                    Activity::Idle => (Glyph::Circle, c.muted_foreground),
                }
            };
            if self.nav.selection.rename == Some(k) {
                rows.push(
                    h_flex()
                        .h(theme::ROW_HEIGHT)
                        .ml(theme::ROW_INSET)
                        .child(Input::new(&self.nav.field))
                        .into_any_element(),
                );
                continue;
            }
            let owner = cx.weak_entity();
            let menu = move |menu: PopupMenu, w: &mut Window, cx: &mut Context<PopupMenu>| {
                let Some(owner) = owner.upgrade() else {
                    return menu;
                };
                Self::thread_menu(owner, k, menu, w, cx)
            };
            let row = h_flex()
                .id(SharedString::from(format!("thread-{s}-{p}-{t}")))
                .group("thread-row")
                .h(theme::ROW_HEIGHT)
                .ml(theme::ROW_INSET)
                .px(theme::ROW_INSET)
                .gap(px(6.))
                .rounded(theme::CONTROL_RADIUS)
                .when(!selected && !multi, |d| {
                    d.hover(|style| style.bg(theme::row_hover(cx)))
                })
                .when(selected, |d| {
                    d.bg(theme::row_selected(cx))
                        .border_1()
                        .border_color(c.border.opacity(0.7))
                })
                .when(multi, |d| {
                    d.bg(c.primary.opacity(0.16))
                        .border_1()
                        .border_color(c.primary)
                })
                .child(Icon::new(mark).size(px(13.)).text_color(color))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .when(!selected && !thread.unread && !multi, |d| {
                            d.text_color(c.muted_foreground)
                        })
                        .when(selected || thread.unread || multi, |d| {
                            d.font_weight(FontWeight::MEDIUM)
                        })
                        .child(thread.title.clone()),
                )
                .when(thread.unread, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .size(px(7.))
                            .rounded_full()
                            .bg(c.primary),
                    )
                })
                .when(thread.pinned && !thread.archived, |d| {
                    d.child(Icon::new(Glyph::Pin).size(px(12.)))
                })
                .child(
                    h_flex()
                        .relative()
                        .justify_end()
                        .w(px(28.))
                        .h_full()
                        .when(self.nav.show_times, |d| {
                            d.child(
                                div()
                                    .group_hover("thread-row", |d| d.opacity(0.))
                                    .text_size(theme::scaled(11.))
                                    .text_color(c.muted_foreground)
                                    .child(age(thread
                                        .updated
                                        .elapsed()
                                        .unwrap_or_default()
                                        .as_secs())),
                            )
                        })
                        .child(
                            div()
                                .absolute()
                                .right_0()
                                .opacity(0.)
                                .group_hover("thread-row", |d| d.opacity(1.))
                                .child(
                                    Button::new(SharedString::from(format!("more-{s}-{p}-{t}")))
                                        .compact()
                                        .ghost()
                                        .icon(Glyph::Ellipsis)
                                        .accessibility_label("Thread actions")
                                        .dropdown_menu(menu.clone()),
                                ),
                        ),
                )
                .on_click(cx.listener(move |this, e, w, cx| this.click_thread(k, e, w, cx)))
                .context_menu(menu);
            rows.push(row.into_any_element());
        }
        rows
    }
}

type Keys = Vec<ThreadKey>;
fn item(
    owner: &Entity<Workspace>,
    keys: &Keys,
    label: impl Into<SharedString>,
    icon: Glyph,
    command: Command,
) -> PopupMenuItem {
    let owner = owner.downgrade();
    let keys = keys.clone();
    PopupMenuItem::new(label)
        .icon(icon)
        .on_click(move |_, w, cx| {
            let _ = owner.update(cx, |this, cx| this.run_thread_action(&keys, command, w, cx));
        })
}

impl Workspace {
    fn move_menu(owner: &Entity<Self>, keys: &Keys, mut menu: PopupMenu, cx: &App) -> PopupMenu {
        for (i, ws) in owner.read(cx).nav.spaces.iter().enumerate() {
            let current = i == keys[0].0;
            menu = menu.item(
                item(
                    owner,
                    keys,
                    ws.name.clone(),
                    Glyph::Folder,
                    Command::Move(i),
                )
                .checked(current)
                .disabled(current),
            );
        }
        menu.separator().item(item(
            owner,
            keys,
            "New workspace…",
            Glyph::Plus,
            Command::NewWorkspace,
        ))
    }
    fn thread_menu(
        owner: Entity<Self>,
        k: ThreadKey,
        mut m: PopupMenu,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        use Command::*;
        let this = owner.read(cx);
        let selection = &this.nav.selection.keys;
        let keys = if selection.contains(&k) {
            selection.clone()
        } else {
            vec![k]
        };
        let n = keys.len();
        let busy = keys.iter().any(|&k| this.busy_thread(k));
        let pinned = keys.iter().all(|&k| this.nav.thread_at(k).pinned);
        let archived = keys.iter().all(|&k| this.nav.thread_at(k).archived);
        let t = this.nav.thread_at(k);
        let (unread, session, can_restore) = (
            t.unread,
            t.session_id.is_some(),
            t.draft.is_empty()
                && t.entries
                    .iter()
                    .any(|e| matches!(e, helm_core::Entry::User { .. })),
        );
        let add = |label, icon, cmd| item(&owner, &keys, label, icon, cmd);
        m = m.min_w(px(248.)).scrollable(true).max_h(px(540.));
        if n > 1 {
            m = m.label(format!("{n} threads selected"));
        } else {
            match this.activity(k) {
                Activity::Waiting | Activity::Running => {
                    m = m
                        .item(add(
                            if this.activity(k) == Activity::Waiting {
                                "Review approval"
                            } else {
                                "Go to latest message"
                            },
                            Glyph::ArrowDown,
                            Latest,
                        ))
                        .item(add("Stop agent", Glyph::CircleStop, Stop).danger())
                        .item(add("View agent activity", Glyph::Activity, Agents))
                        .separator();
                }
                Activity::Failed => {
                    m = m
                        .item(
                            add("Restore failed prompt", Glyph::RotateCcw, Restore)
                                .disabled(!can_restore),
                        )
                        .item(
                            add("Start fresh session", Glyph::RefreshCw, Fresh).disabled(!session),
                        )
                        .item(add("View error details", Glyph::CircleAlert, Latest))
                        .separator();
                }
                _ => {}
            }
            m = m.item(add("Open in new window", Glyph::ExternalLink, Window));
        }
        m = m.item(
            add(
                if pinned {
                    "Unpin"
                } else if n > 1 {
                    "Pin selected"
                } else {
                    "Pin thread"
                },
                Glyph::Pin,
                Pin(!pinned),
            )
            .disabled(archived),
        );
        if n == 1 {
            m = m
                .item(add("Rename", Glyph::Pencil, Rename).action(Box::new(RenameThread)))
                .separator();
            if !busy {
                m = m.item(add("Fork thread", Glyph::GitFork, Fork)).item(add(
                    "Duplicate thread",
                    Glyph::Copy,
                    Duplicate,
                ));
            }
        } else {
            m = m.item(add("Mark as read", Glyph::MailOpen, Unread(false)));
        }
        if !busy {
            let target = owner.clone();
            let group = keys.clone();
            m = m.submenu_with_icon(
                Some(Icon::new(Glyph::FolderInput)),
                "Move to workspace",
                w,
                cx,
                move |m, _, cx| Self::move_menu(&target, &group, m, cx),
            );
        }
        m = m.separator();
        if n == 1 {
            let target = owner.clone();
            let group = keys.clone();
            m = m.submenu_with_icon(
                Some(Icon::new(Glyph::Clipboard)),
                "Copy",
                w,
                cx,
                move |m, _, _| {
                    let copy = |label, icon, what| item(&target, &group, label, icon, Copy(what));
                    m.item(copy("Copy thread title", Glyph::Type, "title"))
                        .item(copy("Copy thread ID", Glyph::Hash, "id"))
                        .item(
                            copy("Copy provider session ID", Glyph::Key, "session")
                                .disabled(!session),
                        )
                        .item(copy("Copy project path", Glyph::Folder, "path"))
                        .item(copy("Copy conversation as Markdown", Glyph::FileText, "md"))
                },
            );
        }
        let target = owner.clone();
        let group = keys.clone();
        m = m
            .submenu_with_icon(
                Some(Icon::new(Glyph::Download)),
                "Export",
                w,
                cx,
                move |m, _, _| {
                    let export =
                        |label, ext| item(&target, &group, label, Glyph::FileText, Export(ext));
                    m.item(export("Markdown (.md)", "md"))
                        .item(export("JSON (.json)", "json"))
                        .item(export("Plain text (.txt)", "txt"))
                },
            )
            .separator();
        if n == 1 {
            m = m
                .item(add("Open in terminal", Glyph::Terminal, Terminal))
                .item(add("Open in file manager", Glyph::FolderOpen, Files))
                .item(add("Show Git changes", Glyph::GitCompare, Changes))
                .separator()
                .item(add(
                    if unread {
                        "Mark as read"
                    } else {
                        "Mark as unread"
                    },
                    Glyph::Mail,
                    Unread(!unread),
                ));
        }
        m.item(
            add(
                if archived {
                    "Restore from archive"
                } else if n > 1 {
                    "Archive selected"
                } else {
                    "Archive thread"
                },
                Glyph::Archive,
                Archive(!archived),
            )
            .disabled(busy),
        )
        .item(
            add(
                if n > 1 {
                    "Delete selected"
                } else {
                    "Delete thread"
                },
                Glyph::Trash,
                Delete,
            )
            .danger()
            .disabled(busy),
        )
    }
    pub(super) fn selection_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let keys = &self.nav.selection.keys;
        let archived = keys.iter().all(|&k| self.nav.thread_at(k).archived);
        let busy = keys.iter().any(|&k| self.busy_thread(k));
        let owner = cx.entity();
        let group = keys.clone();
        let action = |cmd| {
            cx.listener(move |this, _, w, cx| {
                this.run_thread_action(&this.nav.selection.keys.clone(), cmd, w, cx)
            })
        };
        v_flex()
            .m(theme::INSET)
            .p(theme::ROW_INSET)
            .gap(theme::CONTROL_GAP)
            .rounded(theme::CONTROL_RADIUS)
            .border_1()
            .border_color(cx.theme().primary)
            .bg(cx.theme().primary.opacity(0.12))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{} selected", keys.len())),
                    )
                    .child(
                        Button::new("clear")
                            .ghost()
                            .compact()
                            .label("Clear ×")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.nav.selection.clear();
                                cx.notify()
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .child(
                        Button::new("archive-many")
                            .compact()
                            .disabled(busy)
                            .label(if archived { "Restore" } else { "Archive" })
                            .on_click(action(Command::Archive(!archived))),
                    )
                    .child(
                        Button::new("move-many")
                            .compact()
                            .disabled(busy)
                            .label("Move")
                            .dropdown_menu(move |m, _, cx| Self::move_menu(&owner, &group, m, cx)),
                    )
                    .child(
                        Button::new("delete-many")
                            .compact()
                            .danger()
                            .disabled(busy)
                            .label("Delete")
                            .on_click(action(Command::Delete)),
                    ),
            )
    }
}
