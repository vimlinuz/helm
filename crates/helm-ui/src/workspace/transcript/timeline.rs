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
    pub(super) fn timeline(&self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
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
                        let Some(view) = s.transcripts.get_mut(&key) else {
                            return;
                        };
                        if view.example.is_some() != example {
                            return;
                        }
                        // The command widget returns the original row even after filtering.
                        let i = index.row;
                        let entries = view
                            .example
                            .as_ref()
                            .unwrap_or(&s.nav.thread_at(key).entries);
                        let Some(entry) = entries.get(i) else {
                            return;
                        };
                        view.find = None;
                        view.jump = Some(i);
                        let expand = matches!(entry, Entry::Tool { .. }) && view.expanded.insert(i);
                        view.scroller.update(cx, |scroller, cx| {
                            if expand {
                                scroller.remeasure_items(i..i + 1, cx);
                            }
                            scroller.scroll_to_item(i, cx);
                        });
                        cx.notify();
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
