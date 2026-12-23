use super::*;
use gpui_kit::component::{
    Disableable,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
};
use helm_core::provider::{Event, Prompt, Turn};
use helm_core::{Entry, ProviderKind, navigation::Activity};
use sidebar::ThreadKey;
use std::time::{Duration, SystemTime};
use tokio::sync::oneshot;

const COMMAND: &str = "cargo test -p helm-db recovery";

struct Draft {
    input: Entity<TextareaState>,
    model: Entity<InputState>,
    picker_error: bool,
}

impl Draft {
    fn new(
        key: ThreadKey,
        initial: String,
        initial_model: String,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 4)
                .default_value(initial)
                .submit_on_enter(true)
                .placeholder("Ask a follow-up…")
        });
        cx.subscribe_in(
            &input,
            window,
            move |this, source, event, w, cx| match event {
                InputEvent::Change => {
                    if this.transcripts[&key].composer.saved.is_none()
                        && this.transcripts[&key].composer.draft.input == *source
                    {
                        this.nav.thread_mut(key).draft = source.read(cx).value().to_string();
                        this.save_session();
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. }
                    if this.transcripts[&key].composer.draft.input == *source =>
                {
                    this.send(key, w, cx)
                }
                _ => {}
            },
        )
        .detach();
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial_model)
                .placeholder("Provider default")
        });
        cx.subscribe(&model, move |this, source, event, cx| {
            if matches!(event, InputEvent::Change)
                && this.transcripts[&key].example.is_none()
                && this.transcripts[&key].composer.draft.model == source
            {
                let thread = this.nav.thread_mut(key);
                let value = source.read(cx).value().to_string();
                if thread.model != value {
                    thread.model = value;
                    thread.effort = None;
                    this.save_session();
                    cx.notify();
                }
            }
        })
        .detach();
        Self {
            input,
            model,
            picker_error: false,
        }
    }
}

pub(super) struct Composer {
    draft: Draft,
    saved: Option<Draft>,
    waiting: bool,
    connected: bool,
    reply: Option<Task<()>>,
    approval: Option<(String, oneshot::Sender<bool>)>,
    stop: Option<oneshot::Sender<()>>,
}

impl Composer {
    pub(super) fn new(
        key: ThreadKey,
        initial: String,
        initial_model: String,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        Self {
            draft: Draft::new(key, initial, initial_model, w, cx),
            saved: None,
            waiting: false,
            connected: false,
            reply: None,
            approval: None,
            stop: None,
        }
    }
    pub(super) fn open_example(
        &mut self,
        key: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        self.saved = Some(std::mem::replace(
            &mut self.draft,
            Draft::new(key, String::new(), String::new(), w, cx),
        ));
        self.waiting = true;
    }
    pub(super) fn close_example(&mut self) {
        self.reply = None;
        self.waiting = false;
        if let Some(saved) = self.saved.take() {
            self.draft = saved;
        }
    }
}

fn can_send(activity: Activity, text: &str) -> bool {
    !matches!(activity, Activity::Waiting | Activity::Running) && !text.trim().is_empty()
}

impl Workspace {
    pub(super) fn activity(&self, key: ThreadKey) -> Activity {
        if let Some(view) = self.transcripts.get(&key) {
            if view.composer.waiting || view.composer.approval.is_some() {
                return Activity::Waiting;
            }
            if view.composer.reply.is_some() {
                return Activity::Running;
            }
            if view.example.is_some() {
                return Activity::Completed;
            }
        }
        self.nav.thread_at(key).activity
    }
    pub(super) fn session_label(&self) -> &'static str {
        let Some((key, _)) = self.nav.selected_thread() else {
            return "No active session";
        };
        if self
            .transcripts
            .get(&key)
            .is_some_and(|v| v.example.is_some())
        {
            return "Example · Local preview";
        }
        match self.activity(key) {
            Activity::Waiting => "Waiting for approval",
            Activity::Running => match self.transcripts.get(&key) {
                Some(view) if view.composer.stop.is_none() => "Stopping…",
                Some(view) if view.composer.connected => "Connected · Running",
                _ => "Connecting…",
            },
            Activity::Failed => "Turn interrupted or failed",
            _ => self.health
                [usize::from(self.nav.thread_at(key).provider == ProviderKind::OpenCode)]
            .as_ref()
            .map_or("Checking provider…", |h| {
                if h.ready {
                    "Ready · Connects on send"
                } else {
                    h.status
                }
            }),
        }
    }

    fn append_entries(&mut self, key: ThreadKey, entries: Vec<Entry>, cx: &mut Context<Self>) {
        let view = self.transcripts.get_mut(&key).unwrap();
        let count = entries.len();
        if let Some(example) = &mut view.example {
            example.extend(entries);
        } else {
            let thread = self.nav.thread_mut(key);
            thread.entries.extend(entries);
            thread.updated = SystemTime::now();
            thread.activity = Activity::Running;
            if count > 0 && matches!(thread.entries.last(), Some(Entry::User { .. })) {
                thread.draft.clear();
            }
        }
        view.scroller.update(cx, |s, cx| {
            s.append(count, cx);
            s.scroll_to_end(cx);
        });

        cx.notify();
    }

    fn decide(&mut self, key: ThreadKey, allow: bool, cx: &mut Context<Self>) {
        let view = self.transcripts.get_mut(&key).unwrap();
        if let Some((_, decision)) = view.composer.approval.take() {
            let _ = decision.send(allow);
            self.nav.thread_mut(key).activity = Activity::Running;
            cx.notify();
            return;
        }
        if !view.composer.waiting || view.example.is_none() {
            return;
        }
        view.composer.waiting = false;
        let result = if allow {
            transcript::recovery_result()
        } else {
            vec![Entry::Assistant {
                detail: "Example".into(),
                markdown: "Permission denied. I skipped the recovery tests.".into(),
            }]
        };
        self.append_entries(key, result, cx);
    }

    pub(super) fn stop_agent(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        if let Some(view) = self.transcripts.get_mut(&key)
            && let Some(stop) = view.composer.stop.take()
        {
            let _ = stop.send(());
            cx.notify();
        }
    }

    pub(super) fn restore_thread(
        &mut self,
        key: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = self.nav.thread_mut(key);
        if let Some(text) = thread.recover_prompt() {
            if let Some(view) = self.transcripts.get(&key) {
                view.composer.draft.input.update(cx, |s, cx| {
                    s.set_value(text, w, cx);
                    s.focus(w, cx);
                });
            }
            self.save_session();
            cx.notify();
        }
    }
    pub(super) fn fresh_thread(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        let thread = self.nav.thread_mut(key);
        if thread.activity == Activity::Failed {
            thread.session_id = None;
            thread.usage = None;
            thread.entries.push(Entry::Assistant {
                detail: "Session".into(),
                markdown: "The next prompt starts a new session. Earlier messages stay local."
                    .into(),
            });
            thread.activity = Activity::Idle;
            if let Some(view) = self.transcripts.get(&key) {
                view.scroller.update(cx, |s, cx| {
                    s.append(1, cx);
                    s.scroll_to_end(cx);
                });
            }
            self.save_session();
            cx.notify();
        }
    }
    fn send(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.selected_thread().map(|(k, _)| k) != Some(key) {
            return;
        }
        let draft = &self.transcripts[&key].composer.draft;
        let text = draft.input.read(cx).value();
        if !can_send(self.activity(key), &text)
            || (self.transcripts[&key].example.is_none() && self.project_busy(key))
        {
            return;
        }
        let model = draft.model.read(cx).value();
        let thread = self.nav.thread_at(key);
        let prompt = Prompt {
            directory: self.nav.current().project().unwrap().path.clone(),
            session: thread.session_id.clone(),
            provider: thread.provider,
            text: text.to_string(),
            model: (!model.trim().is_empty()).then(|| model.trim().to_owned()),
            effort: thread.effort.clone(),
        };
        let model = prompt.model.as_deref().unwrap_or("Provider default");
        let mut settings = model.to_string();
        if let Some(effort) = &prompt.effort {
            settings.push_str(&format!(" · {effort}"));
        }
        draft.input.update(cx, |input, cx| {
            input.set_value("", w, cx);
            input.focus(w, cx);
        });
        self.append_entries(
            key,
            vec![Entry::User {
                detail: settings,
                text: text.to_string(),
            }],
            cx,
        );
        if self.transcripts[&key].example.is_some() {
            self.append_entries(
                key,
                vec![Entry::Assistant {
                    detail: "Example".into(),
                    markdown: "This preview stays local. Close it to send a real prompt.".into(),
                }],
                cx,
            );
            return;
        }
        let saved = self.store.checkpoint(self.snapshot());
        let Turn { mut events, stop } = self.agents.start(prompt, saved);
        let reply = cx.spawn_in(w, async move |this, cx| {
            while let Some(first) = events.recv().await {
                let mut batch = vec![first];
                if matches!(batch[0], Event::Text(_)) {
                    cx.background_executor()
                        .timer(Duration::from_millis(32))
                        .await;
                    while batch.len() < 128 {
                        let Ok(next) = events.try_recv() else { break };
                        batch.push(next);
                    }
                }
                if this
                    .update_in(cx, |this, w, cx| this.receive(key, batch, w, cx))
                    .unwrap_or(true)
                {
                    return;
                }
            }
            let _ = this.update_in(cx, |this, w, cx| {
                this.receive(
                    key,
                    vec![Event::Finished(Err("Provider disconnected".into()))],
                    w,
                    cx,
                )
            });
        });
        let composer = &mut self.transcripts.get_mut(&key).unwrap().composer;
        composer.stop = Some(stop);
        composer.reply = Some(reply);
    }

    fn receive(
        &mut self,
        key: ThreadKey,
        batch: Vec<Event>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let offscreen = self
            .nav
            .selected_thread()
            .is_none_or(|(selected, _)| selected != key);
        let view = self.transcripts.get_mut(&key).unwrap();
        let thread = self.nav.thread_mut(key);
        let before = thread.entries.len();
        let mut done = false;
        let mut checkpoint = None;
        for event in batch {
            match event {
                Event::Usage(usage) => thread.usage = Some(usage),
                Event::Connected(id, ack) => {
                    checkpoint = Some(ack);
                    view.composer.connected = true;
                    thread.session_id = Some(id);
                }
                Event::Text(text) => match thread.entries.last_mut() {
                    Some(Entry::Assistant { markdown, .. }) => markdown.push_str(&text),
                    _ => thread.entries.push(Entry::Assistant {
                        detail: String::new(),
                        markdown: text,
                    }),
                },
                Event::Tool {
                    summary,
                    output,
                    failed,
                    exit,
                } => thread.entries.push(Entry::Tool {
                    summary,
                    detail: "Tool".into(),
                    output,
                    exit_code: exit,
                    failed,
                }),
                Event::Approval(description, decision) => {
                    view.composer.approval = Some((description, decision));
                    thread.activity = Activity::Waiting;
                }
                Event::Finished(result) => {
                    done = true;
                    thread.unread = offscreen;
                    view.composer.approval = None;
                    view.composer.connected = false;
                    view.composer.stop = None;
                    view.composer.reply = None;
                    thread.activity = match result {
                        Ok(()) => Activity::Completed,
                        Err(error) => {
                            thread.entries.push(Entry::Assistant {
                                detail: "Provider".into(),
                                markdown: error,
                            });
                            Activity::Failed
                        }
                    };
                }
            }
        }
        thread.updated = SystemTime::now();
        let added = thread.entries.len() - before;
        view.scroller.update(cx, |s, cx| {
            if added > 0 {
                s.append(added, cx);
            }
            s.scroll_to_end(cx);
            cx.notify();
        });
        if done
            && self.nav.selected_thread().is_some_and(|(k, _)| k == key)
            && let Some(panel) = &self.git_panel
        {
            panel.update(cx, |panel, cx| panel.refresh(None, w, cx));
        }
        if let Some(ack) = checkpoint {
            let receipt = self.store.checkpoint(self.snapshot());
            cx.spawn(async move |_, _| {
                let _ = ack.send(receipt.await.unwrap_or(false));
            })
            .detach();
        } else {
            self.save_session();
        }

        cx.notify();

        done
    }

    fn pick_files(
        &mut self,
        key: ThreadKey,
        mention: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(if mention {
                "Mention files".into()
            } else {
                "Attach file references".into()
            }),
        });
        let root = self.nav.current().project().unwrap().path.clone();
        let input = self.transcripts[&key].composer.draft.input.clone();
        cx.spawn_in(w, async move |this, cx| {
            let paths = paths.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let draft = &mut this.transcripts.get_mut(&key).unwrap().composer.draft;
                if draft.input != input {
                    return;
                }
                draft.picker_error = false;
                match paths {
                    Ok(Ok(Some(paths))) => input.update(cx, |state, cx| {
                        for path in paths {
                            let name = path.strip_prefix(&root).unwrap_or(&path).display();
                            let text = if mention {
                                format!("@\"{name}\" ")
                            } else {
                                format!("[File: {name}] ")
                            };
                            state.insert(text, w, cx);
                        }
                    }),
                    Ok(Ok(None)) => {}
                    _ => draft.picker_error = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn composer(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let view = &self.transcripts[&key];
        let draft = &view.composer.draft;
        let activity = self.activity(key);
        let waiting = activity == Activity::Waiting;
        let running = activity == Activity::Running;
        let thread = self.nav.thread_at(key);
        let locked = view.example.is_some() || !thread.entries.is_empty();
        let codex = view.example.is_some() || thread.provider == ProviderKind::Codex;
        let provider = if codex { "Codex" } else { "OpenCode" };
        let c = &cx.theme().colors;
        let owner = cx.weak_entity();
        let provider_picker = Button::new("provider")
            .ghost()
            .compact()
            .label(provider)
            .icon(if locked {
                IconName::Check
            } else {
                IconName::ChevronDown
            })
            .disabled(locked)
            .dropdown_menu(move |mut menu, _, _| {
                for (name, kind) in [
                    ("Codex", ProviderKind::Codex),
                    ("OpenCode", ProviderKind::OpenCode),
                ] {
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(name == provider).on_click(
                        move |_, w, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if !this.nav.thread_at(key).entries.is_empty()
                                    || this.transcripts[&key].example.is_some()
                                {
                                    return;
                                }
                                let thread = this.nav.thread_mut(key);
                                if thread.provider != kind {
                                    thread.provider = kind;
                                    thread.model.clear();
                                    thread.effort = None;
                                    this.save_session();
                                    this.transcripts[&key]
                                        .composer
                                        .draft
                                        .model
                                        .update(cx, |s, cx| s.set_value("", w, cx));
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            });
        let owner = cx.weak_entity();
        let reasoning = thread.effort.clone();
        let models = self.health[usize::from(!codex)]
            .as_ref()
            .map(|h| h.models.clone())
            .unwrap_or_default();
        let efforts = models
            .iter()
            .find(|m| {
                if thread.model.is_empty() {
                    m.default
                } else {
                    m.id == thread.model
                }
            })
            .map(|m| m.efforts.clone())
            .unwrap_or_else(|| vec!["low".into(), "medium".into(), "high".into()]);
        let controls = h_flex()
            .id("composer-controls")
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap(px(4.))
            .child(
                Button::new("attach")
                    .ghost()
                    .compact()
                    .icon(IconName::Plus)
                    .tooltip("Attach a file or image by path")
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.pick_files(key, false, w, cx)),
                    ),
            )
            .child(
                Button::new("mention")
                    .ghost()
                    .compact()
                    .label("@")
                    .tooltip("Mention files")
                    .on_click(cx.listener(move |this, _, w, cx| this.pick_files(key, true, w, cx))),
            )
            .child(provider_picker)
            .child(
                div()
                    .w(px(144.))
                    .flex_shrink_0()
                    .child(Input::new(&draft.model).appearance(false)),
            )
            .when(view.example.is_none(), |row| {
                let owner = cx.weak_entity();
                let selected = thread.model.clone();
                row.child(
                    Button::new("model-list")
                        .ghost()
                        .compact()
                        .icon(IconName::ChevronDown)
                        .tooltip("Choose a model or type a custom ID")
                        .dropdown_menu(move |mut menu, _, _| {
                            menu = menu.scrollable(true).max_h(px(340.));
                            for name in std::iter::once(String::new())
                                .chain(models.iter().map(|m| m.id.clone()))
                            {
                                let owner = owner.clone();
                                let label = if name.is_empty() {
                                    "Provider default".to_owned()
                                } else {
                                    name.clone()
                                };
                                menu = menu.item(
                                    PopupMenuItem::new(label)
                                        .checked(name == selected)
                                        .on_click(move |_, w, cx| {
                                            let _ = owner.update(cx, |this, cx| {
                                                let thread = this.nav.thread_mut(key);
                                                if thread.model != name {
                                                    thread.model = name.clone();
                                                    thread.effort = None;
                                                    this.save_session();
                                                    cx.notify();
                                                }
                                                this.transcripts[&key].composer.draft.model.update(
                                                    cx,
                                                    |input, cx| {
                                                        input.set_value(name.clone(), w, cx)
                                                    },
                                                );
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            .when(
                codex && view.example.is_none() && !efforts.is_empty(),
                |row| {
                    row.child(
                        Button::new("reasoning")
                            .ghost()
                            .compact()
                            .label(format!(
                                "Effort · {}",
                                reasoning.as_deref().unwrap_or("Auto")
                            ))
                            .icon(IconName::ChevronDown)
                            .dropdown_menu(move |mut menu, _, _| {
                                for level in
                                    std::iter::once(None).chain(efforts.iter().cloned().map(Some))
                                {
                                    let owner = owner.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(level.clone().unwrap_or("Auto".into()))
                                            .checked(level == reasoning)
                                            .on_click(move |_, _, cx| {
                                                let _ = owner.update(cx, |this, cx| {
                                                    this.nav.thread_mut(key).effort = level.clone();
                                                    this.save_session();
                                                    cx.notify();
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    )
                },
            );
        let busy = view.example.is_none() && self.project_busy(key);
        let action = if running || (waiting && view.example.is_none()) {
            Button::new("stop")
                .label("Stop")
                .disabled(view.composer.stop.is_none())
                .on_click(cx.listener(move |this, _, _, cx| this.stop_agent(key, cx)))
        } else {
            Button::new("send")
                .primary()
                .label("Send")
                .icon(IconName::ArrowUp)
                .disabled(busy || !can_send(activity, &draft.input.read(cx).value()))
                .tooltip(if waiting {
                    "Decide above before sending"
                } else {
                    "Enter to send · Shift+Enter for a new line"
                })
                .on_click(cx.listener(move |this, _, w, cx| this.send(key, w, cx)))
        };
        v_flex()
            .flex_shrink_0()
            .px(px(24.))
            .pb(px(16.))
            .pt(px(8.))
            .gap(px(12.))
            .when(busy, |row|row.child(div().text_color(c.warning).child("An agent is using this folder. Open Agents or choose another worktree.")))
            .when(activity==Activity::Failed,|row|{
                let has_session=thread.session_id.is_some();
                let can_restore=thread.draft.is_empty() && !thread.entries.is_empty();
                row.child(v_flex().gap(px(5.)).child(div().text_color(c.warning).child("Check project changes before retrying. Nothing will be replayed automatically."))
                    .child(h_flex().flex_wrap().gap(px(6.))
                        .child(Button::new("restore-prompt").compact().label("Restore prompt").disabled(!can_restore)
                            .tooltip("Copy the last prompt into an empty draft without sending")
                            .on_click(cx.listener(move |this,_,w,cx|{
                                this.restore_thread(key,w,cx);
                            })))
                        .when(has_session,|row|row.child(Button::new("disconnect-session").compact().label("Start fresh")
                            .tooltip("Keep local history and use a new provider session on the next send")
                            .on_click(cx.listener(move |this,_,_,cx|{
                                this.fresh_thread(key,cx);
                            }))))
                    ))
            })
            .when(waiting, |d| d.child(self.approval(key, cx)))
            .when(draft.picker_error, |d| {
                d.child(
                    div()
                        .text_color(c.warning)
                        .child("File picker unavailable. Enter a path instead."),
                )
            })
            .child(
                v_flex()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.muted)
                    .child(
                        Textarea::new(&draft.input)
                            .appearance(false)
                            .bordered(false),
                    )
                    .child(
                        h_flex()
                            .border_t_1()
                            .border_color(c.border)
                            .p(px(5.))
                            .gap(px(6.))
                            .child(controls)
                            .child(action),
                    ),
            )
    }

    fn approval(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let c = &cx.theme().colors;
        let live = self.transcripts[&key].composer.approval.as_ref();
        v_flex()
            .gap(px(8.))
            .p(px(12.))
            .bg(c.muted)
            .rounded(px(8.))
            .border_1()
            .border_color(c.warning)
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(div().text_color(c.warning).child("◆"))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(
                        if live.is_some() {
                            "Allow this action?"
                        } else {
                            "Run recovery tests?"
                        },
                    ))
                    .child(div().text_color(c.warning).child(if live.is_some() {
                        format!("{:?}", self.nav.thread_at(key).provider)
                    } else {
                        "Codex · Example".into()
                    })),
            )
            .child(
                div()
                    .rounded(px(5.))
                    .p(px(8.))
                    .bg(c.sidebar)
                    .font_family(theme::CODE)
                    .id("approval-details")
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .child(live.map_or_else(|| COMMAND.to_owned(), |(text, _)| text.clone())),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(c.muted_foreground)
                            .child("Decide before sending. Enter won’t approve."),
                    )
                    .child(
                        Button::new("deny").label("Deny").on_click(
                            cx.listener(move |this, _, _, cx| this.decide(key, false, cx)),
                        ),
                    )
                    .child(
                        Button::new("allow-once")
                            .primary()
                            .label("Allow once")
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.decide(key, true, cx)),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Activity, can_send};
    #[test]
    fn sending_requires_text_and_an_available_thread() {
        assert!(!can_send(Activity::Idle, " \n "));
        assert!(!can_send(Activity::Waiting, "approve"));
        assert!(!can_send(Activity::Running, "next"));
        assert!(can_send(Activity::Completed, "next"));
        assert!(can_send(Activity::Idle, "hello"));
    }
}
