use super::*;
use gpui_kit::component::command::{Command, CommandItem, CommandState};

fn summary(i: usize, entry: &Entry, marked: bool) -> String {
    let (role, body) = match entry {
        Entry::User { text, .. } => ("You", text),
        Entry::Summary(text) => ("Summary", text),
        Entry::Assistant { markdown, .. } => ("Agent", markdown),
        Entry::Tool { summary, .. } => ("Tool", summary),
    };
    let preview: String = body
        .trim_start()
        .chars()
        .take(96)
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
        .collect();
    let star = if marked { "★ " } else { "" };
    format!("{star}#{} · {role} · {preview}", i + 1)
}

impl Workspace {
    fn jump_to_entry(&mut self, key: ThreadKey, example: bool, i: usize, cx: &mut Context<Self>) {
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        if view.example.is_some() != example {
            return;
        }
        let entries = view
            .example
            .as_ref()
            .unwrap_or(&self.nav.thread_at(key).entries);
        let Some(entry) = entries.get(i) else {
            return;
        };
        view.find = None;
        view.jump = Some(i);
        let expand = matches!(entry, Entry::Tool { .. }) && view.expanded.insert(i);
        view.jump_to(i, expand);
        cx.notify();
    }

    fn timeline_preview(&self, key: ThreadKey, example: bool, i: usize) -> Option<String> {
        let (selected, thread) = self.nav.selected_thread()?;
        let view = self.transcripts.get(&key)?;
        if key != selected || example != view.example.is_some() {
            return None;
        }
        let entry = view.example.as_ref().unwrap_or(&thread.entries).get(i)?;
        let mut label = summary(i, entry, !example && thread.bookmarks.contains(&i));
        if let Entry::User {
            tokens: Some(t), ..
        } = entry
        {
            label.push_str(&format!("\n{}", turn_usage(*t)));
        }
        Some(label)
    }

    pub(super) fn timeline_rail(
        &self,
        key: ThreadKey,
        count: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let example = self.transcripts[&key].example.is_some();
        let owner = cx.entity();
        let ticks = uniform_list(
            SharedString::from(format!("timeline-{key:?}-{example}")),
            count,
            move |range, _, cx| {
                let ws = owner.read(cx);
                let view = &ws.transcripts[&key];
                let thread = ws.nav.thread_at(key);
                let colors = &cx.theme().colors;
                range
                    .map(|i| {
                        let marked = !example && thread.bookmarks.contains(&i);
                        let active = view.jump == Some(i);
                        let color = if marked {
                            colors.warning
                        } else if active {
                            colors.primary
                        } else {
                            colors.muted_foreground.opacity(0.36)
                        };
                        let hover = colors.foreground;
                        let target = owner.clone();
                        let preview = owner.clone();
                        h_flex()
                            .id(("timeline-tick", i))
                            .group("tick")
                            .w_full()
                            .h(px(6.))
                            .pl(px(6.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .h(px(2.))
                                    .w(px(if active || marked { 15. } else { 11. }))
                                    .bg(color)
                                    .group_hover("tick", move |d| d.bg(hover).w(px(16.))),
                            )
                            .tooltip(move |w, cx| {
                                let ws = preview.read(cx);
                                let label = ws
                                    .timeline_preview(key, example, i)
                                    .unwrap_or_else(|| "Entry unavailable".into());
                                gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx)
                            })
                            .on_click(move |_, _, cx| {
                                target.update(cx, |s, cx| s.jump_to_entry(key, example, i, cx))
                            })
                    })
                    .collect()
            },
        )
        .size_full();
        div()
            .absolute()
            .left_0()
            .top(px(16.))
            .bottom(px(16.))
            .w(px(23.))
            .child(ticks)
    }

    pub(in crate::workspace) fn open_timeline(&self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((key, _)) = self.nav.selected_thread()
            && self.transcripts.contains_key(&key)
        {
            self.timeline(key, w, cx);
        }
    }

    fn timeline(&self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let thread = self.nav.thread_at(key);
        let view = &self.transcripts[&key];
        let example = view.example.is_some();
        let entries = view.example.as_ref().unwrap_or(&thread.entries);
        let items: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let marked = !example && thread.bookmarks.contains(&i);
                let item = CommandItem::new().label(summary(i, entry, marked));
                if marked {
                    item.keywords(["bookmarks"])
                } else {
                    item
                }
            })
            .collect();
        let state = cx.new(|cx| CommandState::new(w, cx));
        let input = state.clone();
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let owner = owner.clone();
            let list = Command::new(&state)
                .max_h(px(360.))
                .placeholder("Search previews, #number or bookmarks")
                .items(items.iter().cloned())
                .on_confirm(move |index, w, cx| {
                    w.close_dialog(cx);
                    let _ = owner.update(cx, |s, cx| {
                        s.jump_to_entry(key, example, index.row, cx);
                    });
                });
            dialog
                .title("Conversation timeline")
                .width(px(540.))
                .centered()
                .child(list)
        });
        w.on_next_frame(move |w, cx| input.update(cx, |state, cx| state.focus(w, cx)));
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, summary};
    #[test]
    fn previews_preserve_entry_numbers_and_unicode() {
        let entry = Entry::User {
            tokens: None,
            text: " α\nβ".into(),
            detail: String::new(),
        };
        assert_eq!(summary(4, &entry, true), "★ #5 · You · α β");
    }
}
