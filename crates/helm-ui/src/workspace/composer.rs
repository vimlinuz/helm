mod context;
use context::ContextAction;
mod editor;
mod notifications;
mod queue;
mod repeat;
mod spelling;
use super::*;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    Disableable, Sizable,
    input::{InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    progress::ProgressCircle,
};
use helm_core::navigation::QueuedPrompt;
use helm_core::provider::{Event, PermissionMode, Prompt, Turn, Usage};
use helm_core::{Entry, ProviderKind, navigation::Activity};
use sidebar::ThreadKey;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tokio::sync::oneshot;

const COMMAND: &str = "cargo test -p helm-db recovery";

pub(super) struct Draft {
    pub(super) input: Entity<TextareaState>,

    pub(super) expanded: bool,
    overlay: Option<editor::Overlay>,
    history: Entity<InputState>,
    cursor: usize,
    error: Option<String>,
    preview: Option<PathBuf>,
    zoom: usize,

    editing: Option<usize>,
    collapsed: bool,
    dismissed: bool,
}

impl Draft {
    fn new(
        key: ThreadKey,
        initial: String,

        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 10)
                .default_value(initial)
                .submit_on_enter(true)
                .placeholder("Ask Helm to build, fix, or explain…")
                .spell_checker(spelling::HelmSpellChecker::new())
        });
        cx.subscribe_in(
            &input,
            window,
            move |this, source, event, w, cx| match event {
                InputEvent::Change => {
                    if this.transcripts.get(&key).is_some_and(|view| {
                        view.composer.saved.is_none() && view.composer.draft.input == *source
                    }) {
                        this.nav.thread_mut(key).draft = source.read(cx).value().to_string();
                        let draft = &mut this.transcripts.get_mut(&key).unwrap().composer.draft;
                        draft.dismissed = false;
                        draft.cursor = 0;
                        draft.error = None;
                        this.save_session();
                    }
                    cx.notify();
                }
                InputEvent::PressEnter {
                    shift: false,
                    secondary,
                } if this.transcripts.get(&key).is_some_and(|view| {
                    view.composer.draft.input == *source
                        && (!view.composer.draft.expanded || *secondary)
                }) =>
                {
                    if this.apply_suggestion(key, w, cx) {
                        return;
                    }
                    this.submit_prompt(key, w, cx);
                }
                _ => {}
            },
        )
        .detach();
        let history =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search prompt history…"));
        cx.subscribe(&history, move |this, _, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(v) = this.transcripts.get_mut(&key)
            {
                v.composer.draft.cursor = 0;
                cx.notify();
            }
        })
        .detach();
        Self {
            input,
            history,

            expanded: false,
            overlay: None,
            cursor: 0,
            error: None,
            preview: None,
            zoom: 1,

            editing: None,
            collapsed: false,
            dismissed: false,
        }
    }
}

pub(super) struct Composer {
    pub(super) draft: Draft,
    saved: Option<Draft>,
    paused: bool,
    checking: bool,
    running_permissions: Option<PermissionMode>,
    pasted: Vec<tempfile::TempPath>,
    waiting: bool,
    usage_start: Option<Usage>,
    connected: bool,
    reply: Option<Task<()>>,
    approval: Option<(String, oneshot::Sender<bool>)>,
    stop: Option<oneshot::Sender<()>>,
}

impl Composer {
    pub(super) fn new(
        key: ThreadKey,
        initial: String,

        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        Self {
            draft: Draft::new(key, initial, w, cx),
            saved: None,
            paused: true,
            checking: false,
            running_permissions: None,
            pasted: vec![],
            waiting: false,
            usage_start: None,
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
            Draft::new(key, String::new(), w, cx),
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

fn quoted(author: &str, text: &str) -> String {
    let mut result = format!("> {author}:\n");
    for line in text.lines() {
        result.push_str("> ");
        result.push_str(line);
        result.push('\n');
    }
    result.push('\n');
    result
}

#[cfg(test)]
mod quote_tests {
    #[test]
    fn preserves_multiline_quotes_and_leaves_space_to_type() {
        assert_eq!(
            super::quoted("You", "λ\r\n\r\n  code"),
            "> You:\n> λ\n> \n>   code\n\n"
        );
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
        }
        view.update_transcript(&self.nav.thread_at(key).entries, count, cx);

        cx.notify();
    }

    fn decide(&mut self, key: ThreadKey, allow: bool, cx: &mut Context<Self>) {
        let view = self.transcripts.get_mut(&key).unwrap();
        if let Some((_, decision)) = view.composer.approval.take() {
            let _ = decision.send(allow);
            if let Some(progress) = &view.progress {
                progress.update(cx, |p, cx| p.set_label("Working", cx));
            }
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
            view.composer.paused = true;
            if let Some(progress) = &view.progress {
                progress.update(cx, |p, cx| p.set_label("Stopping", cx));
            }
            let _ = stop.send(());
            cx.notify();
        }
    }

    pub(super) fn quote_message(
        &mut self,
        key: ThreadKey,
        example: bool,
        author: &str,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::input::Position;
        if self.nav.selected_thread().map(|(k, _)| k) != Some(key) || text.trim().is_empty() {
            return;
        }
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        if view.example.is_some() != example || view.composer.checking {
            return;
        }
        let draft = &mut view.composer.draft;
        draft.overlay = None;
        draft.dismissed = true;
        draft.error = None;
        draft.input.update(cx, |input, cx| {
            input.set_cursor_position(Position::default(), w, cx);
            input.insert(quoted(author, &text), w, cx);
            input.focus(w, cx);
        });
        if !example {
            self.nav.thread_mut(key).draft = draft.input.read(cx).value().to_string();
            self.save_session();
        }
        cx.notify();
    }

    pub(super) fn can_edit_message(&self, key: ThreadKey, cx: &App) -> bool {
        let view = &self.transcripts[&key];
        let composer = &view.composer;
        let thread = self.nav.thread_at(key);
        !composer.checking
            && composer.draft.editing.is_none()
            && composer.draft.input.read(cx).value().is_empty()
            && (view.example.is_some()
                || (thread.draft.is_empty() && thread.attachments.is_empty()))
    }

    pub(super) fn edit_message(
        &mut self,
        key: ThreadKey,
        index: usize,
        example: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.selected_thread().map(|(k, _)| k) != Some(key)
            || !self.can_edit_message(key, cx)
        {
            return;
        }
        let view = self.transcripts.get_mut(&key).unwrap();
        if view.example.is_some() != example {
            return;
        }
        let entries = view
            .example
            .as_ref()
            .unwrap_or(&self.nav.thread_at(key).entries);
        let Some(Entry::User { text, .. }) = entries.get(index) else {
            return;
        };
        let text = text.clone();
        let draft = &mut view.composer.draft;
        draft.overlay = None;
        draft.dismissed = true;
        draft.error = None;
        draft.input.update(cx, |input, cx| {
            input.set_value(text.clone(), w, cx);
            input.focus(w, cx);
        });
        if !example {
            self.nav.thread_mut(key).draft = text;
            self.save_session();
        }
        cx.notify();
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
            thread.set_permissions(thread.permissions.for_new_session());
            thread.usage = None;
            thread.entries.push(Entry::Assistant {
                detail: "Session".into(),
                markdown: "The next prompt starts a new session. Earlier messages stay local."
                    .into(),
            });
            thread.activity = Activity::Idle;
            if let Some(view) = self.transcripts.get_mut(&key) {
                view.update_transcript(&thread.entries, 1, cx);
            }
            self.save_session();
            cx.notify();
        }
    }
    fn submit_prompt(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.selected_thread().map(|(k, _)| k) != Some(key) {
            return;
        }
        let state = &self.transcripts[&key].composer;
        let draft = &state.draft;
        if state.checking {
            return;
        }
        let text = draft.input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let example = self.transcripts[&key].example.is_some();
        if example {
            if !can_send(self.activity(key), &text) {
                return;
            }
            self.clear_input(key, w, cx);
            self.append_entries(
                key,
                vec![
                    Entry::User {
                        tokens: None,
                        detail: "Example".into(),
                        text,
                    },
                    Entry::Assistant {
                        detail: "Example".into(),
                        markdown: "This preview stays local. Close it to send a real prompt."
                            .into(),
                    },
                ],
                cx,
            );
            return;
        }
        if self.project_busy(key) {
            return;
        }
        let t = self.nav.thread_at(key);
        let item = QueuedPrompt {
            text,
            files: t.attachments.clone(),
            model: t.model.clone(),
            effort: t.effort.clone(),
            permissions: t.permissions,
        };
        if t.activity == Activity::Failed
            && repeat::latest_prompt(&t.entries) == Some(item.text.as_str())
        {
            self.confirm_resend(key, item, true, w, cx);
        } else {
            self.prepare_prompt(key, item, false, w, cx);
        }
    }

    fn submit_checked(
        &mut self,
        key: ThreadKey,
        item: QueuedPrompt,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.nav.thread_at(key);
        let draft = &self.transcripts[&key].composer.draft;
        let editing = draft.editing;
        let queue =
            editing.is_some() || !t.queue.is_empty() || !can_send(self.activity(key), &item.text);
        self.clear_input(key, w, cx);
        let t = self.nav.thread_mut(key);
        t.draft.clear();
        t.attachments.clear();
        if queue {
            let state = &mut self.transcripts.get_mut(&key).unwrap().composer;
            if let Some(i) = editing {
                t.queue.insert(i.min(t.queue.len()), item);
            } else {
                if t.queue.is_empty() {
                    state.paused = false;
                }
                t.queue.push(item);
            }
            self.save_session();
            self.advance_queue(key, w, cx);
            cx.notify();
        } else {
            self.dispatch_prompt(key, item, w, cx)
        }
    }
    fn dispatch_prompt(
        &mut self,
        key: ThreadKey,
        item: QueuedPrompt,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.nav.thread_at(key);
        let directory = self.nav.directory(key);
        let mut text = item.text;
        let mut images = Vec::new();
        for path in item.files {
            let label = path.strip_prefix(&directory).unwrap_or(&path).display();
            if context::is_image(&path) {
                text.push_str(&format!(
                    "\n[Image: {}]",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                images.push(path);
            } else {
                let name = label.to_string();
                text.push_str(&format!(
                    "\n[Path: {}]",
                    if name.is_empty() { "." } else { &name }
                ));
            }
        }
        let mut settings = if item.model.is_empty() {
            "Provider default".into()
        } else {
            item.model.clone()
        };
        if let Some(effort) = &item.effort {
            settings.push_str(&format!(" · {effort}"));
        }
        settings.push_str(" · ");
        settings.push_str(context::permission_label(item.permissions));
        let prompt = Prompt {
            directory,
            session: t.session_id.clone(),
            provider: t.provider,
            text: text.clone(),
            model: (!item.model.is_empty()).then_some(item.model),
            effort: item.effort,
            images,
            permissions: item.permissions,
        };
        self.transcripts.get_mut(&key).unwrap().progress =
            Some(cx.new(|_| transcript::TurnProgress::new()));
        self.append_entries(
            key,
            vec![Entry::User {
                tokens: None,
                detail: settings,
                text,
            }],
            cx,
        );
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
        composer.running_permissions = Some(item.permissions);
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
        let stopping = view.composer.stop.is_none();
        let mut approval_requested = false;
        let mut done = false;
        let mut checkpoint = None;
        let text_only = batch.iter().all(|event| matches!(event, Event::Text(_)));
        for event in batch {
            match event {
                Event::Usage(usage) => {
                    if let Some(Entry::User { tokens, .. }) = thread
                        .entries
                        .iter_mut()
                        .rev()
                        .find(|e| matches!(e, Entry::User { .. }))
                    {
                        *tokens = view
                            .composer
                            .usage_start
                            .as_ref()
                            .and_then(|start| usage.tokens_since(start));
                    }
                    thread.usage = Some(usage);
                }
                Event::Connected(id, ack) => {
                    checkpoint = Some(ack);
                    view.composer.connected = true;
                    // A turn without a snapshot must not be charged to the next prompt.
                    let previous = thread.usage.take();
                    view.composer.usage_start = match thread.session_id.as_ref() {
                        None => Some(Usage {
                            cost_usd: Some(0.),
                            ..Usage::default()
                        }),
                        Some(old) if old == &id => previous,
                        _ => None,
                    };
                    thread.session_id = Some(id);
                }
                Event::Summary(text) => thread.entries.push(Entry::Summary(text)),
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
                    duration_ms,
                } => thread.entries.push(Entry::Tool {
                    summary,
                    detail: match duration_ms {
                        Some(ms @ 0..=999) => format!("Tool · {ms} ms"),
                        Some(ms) => format!("Tool · {}.{:02} s", ms / 1000, ms % 1000 / 10),
                        None => "Tool".into(),
                    },
                    output,
                    exit_code: exit,
                    failed,
                }),
                Event::Approval(description, decision) => {
                    approval_requested = true;
                    view.composer.approval = Some((description, decision));
                    thread.activity = Activity::Waiting;
                }
                Event::Finished(result) => {
                    done = true;
                    view.progress = None;
                    view.composer.running_permissions = None;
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
        if let Some(progress) = &view.progress {
            let label = if stopping {
                "Stopping"
            } else if view.composer.approval.is_some() {
                "Waiting for approval"
            } else if matches!(thread.entries.last(), Some(Entry::Assistant { .. })) {
                "Responding"
            } else {
                "Working"
            };
            progress.update(cx, |p, cx| p.set_label(label, cx));
        }
        thread.updated = SystemTime::now();
        let added = thread.entries.len() - before;
        if done || approval_requested {
            notifications::notify(
                thread.provider,
                thread.activity,
                offscreen || !w.is_window_active() || self.expanded,
                stopping,
                cx,
            );
        }
        if text_only && added == 0 {
            view.update_assistant_markdown(&thread.entries, cx);
        } else {
            view.update_transcript(&thread.entries, added, cx);
        }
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

        if done {
            if self.nav.thread_at(key).activity == Activity::Completed {
                self.advance_queue(key, w, cx);
            } else {
                self.transcripts.get_mut(&key).unwrap().composer.paused = true;
            }
        }
        cx.notify();
        done
    }

    pub(super) fn composer(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let view = &self.transcripts[&key];
        let draft = &view.composer.draft;
        let activity = self.activity(key);
        let waiting = activity == Activity::Waiting;
        let running = activity == Activity::Running;
        let thread = self.nav.thread_at(key);

        let codex = view.example.is_some() || thread.provider == ProviderKind::Codex;
        let c = &cx.theme().colors;
        let owner = cx.weak_entity();
        let reasoning = thread.effort.clone();
        let efforts = self.health[usize::from(!codex)]
            .iter()
            .flat_map(|h| &h.models)
            .find(|m| {
                if thread.model.is_empty() {
                    m.default
                } else {
                    m.id == thread.model
                }
            })
            .map(|m| m.efforts.clone())
            .unwrap_or_default();
        let controls = h_flex()
            .id("composer-controls")
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap(theme::CONTROL_GAP)
            .when(view.example.is_none(), |d| {
                d.child(self.context_button(key, cx)).child(
                    Button::new("mention")
                        .ghost()
                        .compact()
                        .label("@")
                        .tooltip("Mention a file or folder")
                        .on_click(cx.listener(move |s, _, w, cx| s.insert_prompt(key, "@", w, cx))),
                )
            })
            .child(self.model_button(key, cx))
            .when(
                view.example.is_none() && (!efforts.is_empty() || reasoning.is_some()),
                |row| {
                    row.child(
                        Button::new("reasoning")
                            .ghost()
                            .compact()
                            .label(reasoning.clone().unwrap_or_else(|| "Auto".to_owned()))
                            .icon(IconName::ChevronDown)
                            .dropdown_menu(move |mut menu, _, _| {
                                menu = menu.label(if codex {
                                    "Reasoning effort"
                                } else {
                                    "Model variant"
                                });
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
        let controls = controls.when(view.example.is_none(), |d| {
            d.child(self.permission_button(key, cx))
        });
        let busy = view.example.is_none() && self.project_busy(key);
        let active = view.example.is_none() && (running || waiting);
        let has_text = !draft.input.read(cx).value().trim().is_empty();
        let action = if running || (waiting && view.example.is_none()) {
            Button::new("stop")
                .label("Stop")
                .disabled(view.composer.stop.is_none())
                .on_click(cx.listener(move |this, _, _, cx| this.stop_agent(key, cx)))
        } else {
            Button::new("send")
                .primary()
                .icon(IconName::ArrowUp)
                .disabled(busy || !can_send(activity, &draft.input.read(cx).value()))
                .tooltip(if waiting {
                    "Decide above before sending"
                } else {
                    "Enter to send · Shift+Enter for a new line"
                })
                .when(!thread.queue.is_empty() || draft.editing.is_some(), |b| {
                    b.label(if draft.editing.is_some() {
                        "Save"
                    } else {
                        "Queue"
                    })
                })
                .on_click(cx.listener(move |this, _, w, cx| this.submit_prompt(key, w, cx)))
        };
        v_flex()
            .when(draft.expanded,|d|d.flex_1().min_h_0()).when(!draft.expanded,|d|d.flex_shrink_0())
            .px(px(16.))
            .pb(px(12.))
            .pt(px(6.))
            .gap(theme::SECTION_GAP)
            .when(busy, |row|row.child(div().p(theme::ROW_INSET).rounded(theme::CONTROL_RADIUS).bg(c.warning.opacity(0.12)).text_color(c.warning).child("An agent is using this folder. Open Agents or choose another worktree.")))
            .when(activity==Activity::Failed,|row|{
                let has_session=thread.session_id.is_some();
                let can_restore=thread.draft.is_empty() && !thread.entries.is_empty();
                row.child(v_flex().gap(theme::CONTROL_GAP).p(theme::ROW_INSET).rounded(theme::CONTROL_RADIUS).bg(c.warning.opacity(0.12))
                    .child(div().text_color(c.warning).child("Check project changes before retrying. Nothing will be replayed automatically."))
                    .child(h_flex().flex_wrap().gap(theme::CONTROL_GAP)
                        .when(self.repeatable(key).is_some(), |row| row.child(Button::new("retry-prompt").compact().label("Retry…")
                            .disabled(busy).tooltip("Review and resend the last request")
                            .on_click(cx.listener(move |this,_,w,cx| this.confirm_repeat(key,w,cx)))))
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
            .when_some(view.composer.running_permissions.filter(|mode| *mode != thread.permissions), |d, mode| {
                d.child(div().text_color(c.warning).child(format!("Current turn · {}. New permissions apply to future prompts.", context::permission_label(mode))))
            })
            .when(waiting, |d| d.child(self.approval(key, cx)))
            .when(view.example.is_none()&&!thread.queue.is_empty(),|d|d.child(self.queue_panel(key,cx)))
            .when(draft.editing.is_some(),|d|d.child(h_flex().gap(theme::CONTROL_GAP).child("Editing queued prompt").child(Button::new("cancel-edit").ghost().compact().label("Keep as draft").on_click(cx.listener(move|s,_,_,cx|{s.transcripts.get_mut(&key).unwrap().composer.draft.editing=None;cx.notify();})))))
            .when(view.composer.checking,|d|d.child(div().text_color(c.muted_foreground).child("Checking attachments…")))
            .when_some(draft.error.clone(),|d,e|d.child(div().text_color(c.warning).child(e)))
            .child(
                v_flex().id("prompt-surface")
                    .when(draft.expanded,|d|d.flex_1().min_h_0())
                    .rounded(theme::SURFACE_RADIUS)
                    .border_1()
                    .border_color(c.border)
                    .bg(c.muted)
                    .shadow_sm()
                    .when(view.example.is_none(),|d|d.drag_over::<ExternalPaths>(|style,_,_,cx|style.border_color(cx.theme().primary).bg(cx.theme().accent))
                    .on_drop(cx.listener(move|s,files:&ExternalPaths,w,cx|s.attach(key,files.paths().to_vec(),w,cx)))
                    .child(self.context_strip(key,cx)))
                    .when(draft.expanded,|d|d.child(div().px(px(12.)).pt(px(8.)).text_size(theme::scaled(12.)).text_color(c.muted_foreground).child("Edit prompt")))
                    .child(self.prompt_editor(key,cx))
                    .child(
                        h_flex()
                            .border_t_1()
                            .border_color(c.border)
                            .p(theme::ROW_INSET)
                            .gap(theme::CONTROL_GAP)
                            .child(controls)
                            .when_some(thread.usage.as_ref().and_then(|u|u.context).filter(|(_,limit)|*limit>0&&view.example.is_none()),|d,(used,limit)|{
                                let percent=100.*used as f32/limit as f32;
                                d.child(h_flex().id("show-usage").cursor_pointer().on_click(cx.listener(move|s,_,w,cx|s.add_context(key,ContextAction::Usage,w,cx))).gap(px(4.)).text_size(theme::scaled(11.)).text_color(c.muted_foreground)
                                .child(ProgressCircle::new("context").with_size(px(15.)).value(percent).color(if percent>=95.{c.danger}else if percent>=75.{c.warning}else{c.primary}).accessibility_label("Context used"))
                                .child(format!("{percent:.0}%")))
                            })
                            .child(action)
                            .when(active&&has_text,|d|d.child(Button::new("enqueue").compact().primary().label(if draft.editing.is_some(){"Save"}else{"Queue"}).on_click(cx.listener(move|s,_,w,cx|s.submit_prompt(key,w,cx))))),
                    ),
            )
            .child(h_flex().justify_between().gap(theme::SECTION_GAP).text_size(theme::scaled(11.)).text_color(c.muted_foreground)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(theme::CONTROL_GAP)
                        .when(draft.expanded, |d| d.child(theme::keycap("Ctrl+Enter", cx)).child("to send ·").child(theme::keycap("Esc", cx)).child("to collapse"))
                        .when(!draft.expanded && active, |d| d.child(theme::keycap("Enter", cx)).child("to queue ·").child(theme::keycap("Shift+Enter", cx)).child("for newline"))
                        .when(!draft.expanded && !active, |d| d.child(theme::keycap("Enter", cx)).child("to send ·").child(theme::keycap("Shift+Enter", cx)).child("for newline ·").child(theme::keycap("/", cx)).child("for commands")),
                )
                .child(format!("{} chars",draft.input.read(cx).value().chars().count())))
    }

    fn approval(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let c = &cx.theme().colors;
        let live = self.transcripts[&key].composer.approval.as_ref();
        v_flex()
            .gap(theme::SECTION_GAP)
            .p(px(10.))
            .bg(c.muted)
            .rounded(theme::SURFACE_RADIUS)
            .border_1()
            .border_color(c.warning.opacity(0.7))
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
                    .child(theme::badge(
                        if live.is_some() {
                            format!("{:?}", self.nav.thread_at(key).provider)
                        } else {
                            "Codex · Example".into()
                        },
                        c.warning,
                        c.warning,
                    )),
            )
            .child(
                div()
                    .rounded(theme::CONTROL_RADIUS)
                    .p(theme::ROW_INSET)
                    .bg(c.sidebar)
                    .font_family(theme::CODE)
                    .id("approval-details")
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .child(live.map_or_else(|| COMMAND.to_owned(), |(text, _)| text.clone())),
            )
            .child(
                h_flex()
                    .gap(theme::CONTROL_GAP)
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
