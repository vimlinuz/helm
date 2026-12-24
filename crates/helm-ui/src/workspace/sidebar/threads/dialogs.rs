use super::*;
use gpui_kit::component::{
    button::ButtonVariant, checkbox::Checkbox, dialog::DialogButtonProps, radio::Radio,
};
use std::{cell::Cell, rc::Rc};

impl Workspace {
    pub(super) fn confirm_delete(&self, keys: Keys, w: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        let label = if keys.len() == 1 {
            "Delete thread".to_owned()
        } else {
            format!("Delete {} threads", keys.len())
        };
        let names = keys
            .iter()
            .map(|&k| self.nav.thread_at(k).title.clone())
            .collect::<Vec<_>>();
        let prompt = "Permanently remove the selected conversations and drafts from Helm?";
        let warning = "This cannot be undone. Git files and provider sessions stay unchanged.";
        w.open_alert_dialog(cx, move |d, _, _| {
            let owner = owner.clone();
            let keys = keys.clone();
            d.centered()
                .confirm()
                .title(format!("{label}?"))
                .description(
                    v_flex()
                        .gap(px(10.))
                        .child(prompt)
                        .child(
                            div()
                                .id("delete-list")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .children(
                                    names
                                        .iter()
                                        .map(|name| div().truncate().child(format!("• {name}"))),
                                ),
                        )
                        .child(warning),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(label.clone())
                        .ok_variant(ButtonVariant::Danger),
                )
                .on_ok(move |_, w, cx| {
                    owner
                        .update(cx, |this, cx| {
                            if !this.available(&keys) {
                                w.push_notification(
                                    "Stop active agents before deleting threads",
                                    cx,
                                );
                                return false;
                            }
                            for &k in &keys {
                                this.nav.spaces[k.0].projects[k.1].remove(k.2);
                                this.transcripts.remove(&k);
                            }
                            this.nav.selection.clear();
                            this.save_session();
                            cx.notify();
                            true
                        })
                        .unwrap_or(true)
                })
        });
    }
    pub(super) fn new_space_dialog(&self, keys: Keys, w: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Workspace name"));
        w.open_alert_dialog(cx, move |d, _, _| {
            let owner = owner.clone();
            let keys = keys.clone();
            let input = input.clone();
            d.centered()
                .title("Move to new workspace")
                .description(Input::new(&input))
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_text("Create and move"),
                )
                .on_ok(move |_, w, cx| {
                    let value = input.read(cx).value();
                    let name = value.trim();
                    owner
                        .update(cx, |this, cx| {
                            if name.is_empty()
                                || name.chars().count() > 32
                                || this
                                    .nav
                                    .spaces
                                    .iter()
                                    .any(|s| s.name.eq_ignore_ascii_case(name))
                            {
                                w.push_notification("Enter a unique name (1–32 characters)", cx);
                                return false;
                            }
                            if !this.available(&keys) {
                                return false;
                            }
                            let index = this.nav.spaces.len();
                            this.nav.spaces.push(Model::new(name.into()));
                            this.move_threads(&keys, index, w, cx);
                            true
                        })
                        .unwrap_or(true)
                })
        });
    }
    pub(in crate::workspace) fn fork_dialog(
        &self,
        k: ThreadKey,
        through: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        let project = &self.nav.spaces[k.0].projects[k.1];
        let t = &project.threads[k.2];
        if !self.available(&[k]) || through.is_some_and(|end| !(1..=t.entries.len()).contains(&end))
        {
            w.push_notification("Wait for the active turn to finish before forking", cx);
            return;
        }
        let source = format!("{} / {}", project.name(), t.title);
        let count = t.entries.len();
        let title =
            cx.new(|cx| InputState::new(w, cx).default_value(format!("{} (fork)", t.title)));
        let branch =
            cx.new(|cx| InputState::new(w, cx).placeholder("New branch, e.g. feat/sidebar"));
        let checkpoint = cx.new(|cx| {
            InputState::new(w, cx).default_value(
                through
                    .unwrap_or_else(|| count.saturating_sub(1).max(1))
                    .to_string(),
            )
        });
        let partial = Rc::new(Cell::new(through.is_some()));
        let isolated = Rc::new(Cell::new(false));
        let note = "History is copied locally. The next prompt starts a new provider session.";
        w.open_alert_dialog(cx, move |d, _, cx| {
            let owner = owner.clone();
            let (full, part, work) = (partial.clone(), partial.clone(), isolated.clone());
            let (partial, isolated) = (partial.clone(), isolated.clone());
            let (title, branch, checkpoint) = (title.clone(), branch.clone(), checkpoint.clone());
            d.centered()
                .close_button(true)
                .width(px(480.))
                .title("Fork thread")
                .description(
                    v_flex()
                        .gap(px(10.))
                        .child(
                            div()
                                .bg(cx.theme().sidebar)
                                .p(px(8.))
                                .truncate()
                                .child(source.clone()),
                        )
                        .child("New thread title")
                        .child(Input::new(&title))
                        .child("Conversation context")
                        .child(
                            Radio::new("full")
                                .checked(!partial.get())
                                .label(format!("Full conversation history ({count} entries)"))
                                .on_click(move |_, w, _| {
                                    full.set(false);
                                    w.refresh()
                                }),
                        )
                        .child(
                            Radio::new("partial")
                                .disabled(count == 0)
                                .checked(partial.get())
                                .label("Up to selected checkpoint")
                                .on_click(move |_, w, _| {
                                    part.set(true);
                                    w.refresh()
                                }),
                        )
                        .when(partial.get(), |d| {
                            d.child(format!("Include through entry (1–{count})"))
                                .child(Input::new(&checkpoint))
                        })
                        .child(div().text_color(cx.theme().muted_foreground).child(note))
                        .child(
                            Checkbox::new("isolated")
                                .checked(isolated.get())
                                .label("Create isolated Git worktree")
                                .on_click(move |v, w, _| {
                                    work.set(*v);
                                    w.refresh()
                                }),
                        )
                        .when(isolated.get(), |d| d.child(Input::new(&branch))),
                )
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_text("Fork thread"),
                )
                .on_ok(move |_, w, cx| {
                    let title = title.read(cx).value();
                    let title = title.trim();
                    let branch = branch.read(cx).value().trim().to_owned();
                    let end = if partial.get() {
                        checkpoint
                            .read(cx)
                            .value()
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .filter(|n| (1..=count).contains(n))
                    } else {
                        Some(count)
                    };
                    let Some(end) = end else {
                        w.push_notification("Select a valid checkpoint", cx);
                        return false;
                    };
                    if title.is_empty() || isolated.get() && branch.is_empty() {
                        w.push_notification("Enter a title and a branch for an isolated fork", cx);
                        return false;
                    }
                    owner
                        .update(cx, |this, cx| {
                            if !this.available(&[k]) {
                                return false;
                            }
                            let thread = this.nav.thread_at(k).fork(title.into(), end);
                            let path = this.nav.spaces[k.0].projects[k.1].path.clone();
                            if isolated.get() {
                                let task = cx
                                    .background_executor()
                                    .spawn(async move { worktrees::create(&path, &branch) });
                                cx.spawn_in(w, async move |this, cx| {
                                    let result = task.await;
                                    let _ = this.update_in(cx, |this, w, cx| match result {
                                        Ok(path) => this.insert_thread(k.0, path, thread, w, cx),
                                        Err(e) => w.push_notification(
                                            format!("Could not create fork: {e}"),
                                            cx,
                                        ),
                                    });
                                })
                                .detach();
                            } else {
                                this.insert_thread(k.0, path, thread, w, cx);
                            }
                            true
                        })
                        .unwrap_or(true)
                })
        });
    }
}
