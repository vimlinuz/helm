use super::*;

#[derive(Clone)]
struct DraggedPrompt {
    key: ThreadKey,
    position: usize,
    text: String,
}
impl Render for DraggedPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = div()
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .p(px(8.))
            .rounded(theme::CONTROL_RADIUS)
            .w(px(240.))
            .truncate()
            .child(self.text.clone());
        if cx.reduce_motion() {
            preview.into_any_element()
        } else {
            preview
                .with_animation(
                    "queue-lift",
                    Animation::new(Duration::from_millis(110)),
                    |d, t| d.opacity(0.65 + 0.35 * t),
                )
                .into_any_element()
        }
    }
}

impl Workspace {
    pub(super) fn advance_queue(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let state = &self.transcripts[&key].composer;
        let t = self.nav.thread_at(key);
        if state.checking
            || state.paused
            || state.draft.editing.is_some()
            || state.saved.is_some()
            || t.archived
            || t.removed
            || self.project_busy(key)
            || matches!(self.activity(key), Activity::Running | Activity::Waiting)
        {
            return;
        }
        let Some(item) = t.queue.first() else { return };
        self.prepare_prompt(key, item.clone(), true, w, cx);
    }
    pub(super) fn queue_panel(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let state = &self.transcripts[&key].composer;
        let t = self.nav.thread_at(key);
        let c = &cx.theme().colors;
        let collapsed = state.draft.collapsed;
        let editing = state.draft.editing.is_some();
        let mut panel = v_flex()
            .bg(c.sidebar)
            .rounded(theme::CONTROL_RADIUS)
            .p(theme::ROW_INSET)
            .gap(theme::CONTROL_GAP)
            .child(
                h_flex()
                    .gap(theme::CONTROL_GAP)
                    .child(
                        Button::new("fold-queue")
                            .compact()
                            .ghost()
                            .icon(if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .label(format!("Queued · {}", t.queue.len()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.transcripts
                                    .get_mut(&key)
                                    .unwrap()
                                    .composer
                                    .draft
                                    .collapsed = !collapsed;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("pause-queue")
                            .compact()
                            .disabled(editing || self.project_busy(key))
                            .label(if state.paused { "Resume" } else { "Pause" })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let state = &mut s.transcripts.get_mut(&key).unwrap().composer;
                                state.paused = !state.paused;
                                s.advance_queue(key, w, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("clear-queue")
                            .compact()
                            .ghost()
                            .disabled(editing)
                            .label("Clear")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.nav.thread_mut(key).queue.clear();
                                s.save_session();
                                cx.notify();
                            })),
                    ),
            );
        if !collapsed {
            let mut list = v_flex()
                .id("queue-list")
                .max_h(px(118.))
                .overflow_y_scroll();
            for (i, item) in t.queue.iter().enumerate() {
                list = list.child(
                    h_flex()
                        .id(("queue-line", i))
                        .h(theme::ROW_HEIGHT)
                        .flex_shrink_0()
                        .rounded(theme::CONTROL_RADIUS)
                        .bg(theme::row_surface(cx).opacity(0.75))
                        .border_1()
                        .border_color(c.border.opacity(0.55))
                        .when(!editing, |row| {
                            row.drag_over::<DraggedPrompt>(|style, _, _, cx| {
                                style.bg(cx.theme().accent)
                            })
                            .on_drop(cx.listener(move |s, drag: &DraggedPrompt, _, cx| {
                                let items = &mut s.nav.thread_mut(key).queue;
                                if drag.key == key
                                    && i < items.len()
                                    && items
                                        .get(drag.position)
                                        .is_some_and(|p| p.text == drag.text)
                                {
                                    let item = items.remove(drag.position);
                                    items.insert(i, item);
                                    s.save_session();
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .id(("queue-drag", i))
                                    .cursor_pointer()
                                    .child(Icon::new(Glyph::GripVertical).size(px(14.)))
                                    .on_drag(
                                        DraggedPrompt {
                                            key,
                                            position: i,
                                            text: item.text.clone(),
                                        },
                                        |drag, _, _, cx| cx.new(|_| drag.clone()),
                                    ),
                            )
                        })
                        .gap(theme::CONTROL_GAP)
                        .px(theme::ROW_INSET)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(theme::scaled(12.))
                                .child(format!(
                                    "{}. {} · {}",
                                    i + 1,
                                    context::permission_label(item.permissions),
                                    item.text
                                )),
                        )
                        .child(
                            Button::new(("up", i))
                                .ghost()
                                .compact()
                                .disabled(i == 0 || editing)
                                .icon(IconName::ArrowUp)
                                .tooltip("Move earlier")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let q = &mut s.nav.thread_mut(key).queue;
                                    if i > 0 && i < q.len() {
                                        q.swap(i - 1, i);
                                        s.save_session();
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new(("edit", i))
                                .ghost()
                                .compact()
                                .label("Edit")
                                .disabled(
                                    editing || !t.draft.is_empty() || !t.attachments.is_empty(),
                                )
                                .tooltip("Move to empty editor and pause queue")
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    let t = s.nav.thread_mut(key);
                                    if i >= t.queue.len()
                                        || !t.draft.is_empty()
                                        || !t.attachments.is_empty()
                                    {
                                        return;
                                    }
                                    let item = t.queue.remove(i);
                                    t.attachments = item.files;
                                    t.draft = item.text.clone();
                                    t.model = item.model;
                                    t.effort = item.effort;
                                    t.set_permissions(item.permissions);
                                    let state = &mut s.transcripts.get_mut(&key).unwrap().composer;
                                    state.paused = true;
                                    state.draft.editing = Some(i);
                                    state.draft.input.update(cx, |input, cx| {
                                        input.set_value(item.text, w, cx);
                                        input.focus(w, cx);
                                    });
                                    s.save_session();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("remove", i))
                                .ghost()
                                .compact()
                                .icon(IconName::Close)
                                .disabled(editing)
                                .tooltip("Remove queued prompt")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let q = &mut s.nav.thread_mut(key).queue;
                                    if i < q.len() {
                                        q.remove(i);
                                        s.save_session();
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            }
            panel = panel.child(list);
        }
        panel
    }
}
