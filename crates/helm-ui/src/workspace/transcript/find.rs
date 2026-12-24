use super::*;

use gpui_kit::base::text::TextViewState;
use gpui_kit::component::{
    Disableable,
    input::{Enter, Escape, Input, InputEvent, InputState},
};

pub(super) struct Find {
    input: Entity<InputState>,
    hits: Vec<usize>,
    position: usize,
}

fn matches(entries: &[Entry], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return vec![];
    }
    let contains = |s: &str| s.to_lowercase().contains(&needle);
    entries
        .iter()
        .enumerate()
        .filter_map(|(i, entry)| {
            let hit = match entry {
                Entry::User { text, .. } => contains(text),
                Entry::Summary(text) => contains(text),
                Entry::Assistant { markdown, .. } => contains(markdown),
                Entry::Tool {
                    summary,
                    detail,
                    output,
                    ..
                } => contains(summary) || contains(detail) || contains(output),
            };
            hit.then_some(i)
        })
        .collect()
}

impl Find {
    pub(super) fn current(&self) -> Option<usize> {
        self.hits.get(self.position).copied()
    }

    pub(super) fn bar(&self, key: ThreadKey, cx: &Context<Workspace>) -> impl IntoElement {
        let count = self.hits.len();
        let label = if self.input.read(cx).value().trim().is_empty() {
            String::new()
        } else if count == 0 {
            "No matches".into()
        } else {
            format!("{} of {count}", self.position + 1)
        };
        h_flex()
            .flex_shrink_0()
            .mx(px(24.))
            .py(px(6.))
            .gap(px(6.))
            .capture_action(cx.listener(move |s, a: &Enter, _, cx| {
                cx.stop_propagation();
                s.move_find(key, Some(a.shift), cx)
            }))
            .capture_action(cx.listener(move |s, _: &Escape, w, cx| {
                cx.stop_propagation();
                s.close_find(key, w, cx)
            }))
            .capture_action(cx.listener(move |s, _: &CancelPanel, w, cx| {
                cx.stop_propagation();
                s.close_find(key, w, cx)
            }))
            .child(div().flex_1().min_w_0().child(Input::new(&self.input)))
            .child(div().text_color(cx.theme().muted_foreground).child(label))
            .child(
                Button::new("find-prev")
                    .compact()
                    .ghost()
                    .icon(IconName::ChevronUp)
                    .tooltip("Previous match (Shift+Enter)")
                    .disabled(count == 0)
                    .on_click(cx.listener(move |s, _, _, cx| s.move_find(key, Some(true), cx))),
            )
            .child(
                Button::new("find-next")
                    .compact()
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .tooltip("Next match (Enter)")
                    .disabled(count == 0)
                    .on_click(cx.listener(move |s, _, _, cx| s.move_find(key, Some(false), cx))),
            )
            .child(
                close_button("close-find", cx)
                    .tooltip("Close search (Esc)")
                    .on_click(cx.listener(move |s, _, w, cx| s.close_find(key, w, cx))),
            )
    }
}

impl Workspace {
    pub(in crate::workspace) fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.panel.is_some() || self.picker.is_some() {
            return;
        }
        let Some((key, thread)) = self.nav.selected_thread() else {
            return;
        };
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        if view.example.as_ref().unwrap_or(&thread.entries).is_empty() {
            return;
        }
        self.expanded = false;
        let draft = &mut view.composer.draft;
        if draft.expanded {
            draft.expanded = false;
            draft
                .input
                .update(cx, |i, cx| i.set_submit_on_enter(true, cx));
        }
        view.jump = None;
        let find = view.find.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("Find in conversation…"));
            cx.subscribe(&input, move |s, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    s.move_find(key, None, cx);
                }
            })
            .detach();
            Find {
                input,
                hits: vec![],
                position: 0,
            }
        });
        find.input.update(cx, |i, cx| {
            i.focus(w, cx);
            i.select_all(w, cx);
        });
        cx.notify();
    }

    fn close_find(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let view = self.transcripts.get_mut(&key).unwrap();
        view.find = None;
        view.composer.draft.input.update(cx, |i, cx| i.focus(w, cx));
        cx.notify();
    }

    fn move_find(&mut self, key: ThreadKey, backwards: Option<bool>, cx: &mut Context<Self>) {
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        let Some(find) = &mut view.find else { return };
        let entries = view
            .example
            .as_ref()
            .unwrap_or(&self.nav.thread_at(key).entries);
        if let Some(back) = backwards {
            let n = find.hits.len();
            if n == 0 {
                return;
            }
            find.position = if back {
                (find.position + n - 1) % n
            } else {
                (find.position + 1) % n
            };
        } else {
            find.hits = matches(entries, &find.input.read(cx).value());
            find.position = 0;
        }
        if let Some(index) = find.current() {
            let mut expand = false;
            if matches!(entries[index], Entry::Tool { .. }) {
                let start = super::tool_group_start(entries, index);
                let (count, _) = super::group_summary(&entries[start..]);
                if view.tool_groups.insert(start) {
                    view.scroller.remeasure_items(start..start + count);
                }
                expand = view.expanded.insert(index);
            }
            view.jump_to(index, expand);
        }
        cx.notify();
    }
}

// An event batch can extend the last assistant message before appending rows.
fn refresh_tail(hits: &mut Vec<usize>, entries: &[Entry], added: usize, query: &str) {
    let start = entries.len().saturating_sub(added + 1);
    hits.truncate(hits.partition_point(|&i| i < start));
    hits.extend(
        matches(&entries[start..], query)
            .into_iter()
            .map(|i| start + i),
    );
}

impl TranscriptView {
    pub(in crate::workspace) fn update_assistant_markdown(
        &mut self,
        entries: &[Entry],
        cx: &mut Context<Workspace>,
    ) {
        for (index, entry) in entries.iter().enumerate().rev() {
            let Entry::Assistant { markdown, .. } = entry else {
                continue;
            };
            let markdown: SharedString = markdown.clone().into();
            if self
                .rendered_assistant_markdown
                .get(&index)
                .is_some_and(|rendered| rendered == &markdown)
            {
                break;
            }
            if let Some(state) = self.assistant_markdown.get(&index) {
                state.update(cx, |state, cx| state.set_text(&markdown, cx));
            } else {
                let state = cx.new(|cx| TextViewState::markdown(&markdown, cx));
                self.assistant_markdown.insert(index, state);
            }
            self.rendered_assistant_markdown.insert(index, markdown);
            self.presentation_revision = self.presentation_revision.wrapping_add(1);
            break;
        }
    }

    pub(in crate::workspace) fn update_transcript(
        &mut self,
        entries: &[Entry],
        added: usize,
        cx: &mut Context<Workspace>,
    ) {
        let entries = self.example.as_deref().unwrap_or(entries);

        let mut active_indices = HashSet::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let Entry::Assistant { markdown, .. } = entry else {
                continue;
            };
            active_indices.insert(index);
            let markdown: SharedString = markdown.clone().into();
            if self
                .rendered_assistant_markdown
                .get(&index)
                .is_some_and(|rendered| rendered == &markdown)
            {
                continue;
            }
            if let Some(state) = self.assistant_markdown.get(&index) {
                state.update(cx, |state, cx| state.set_text(&markdown, cx));
            } else {
                let state = cx.new(|cx| TextViewState::markdown(&markdown, cx));
                self.assistant_markdown.insert(index, state);
            }
            self.rendered_assistant_markdown.insert(index, markdown);
            self.presentation_revision = self.presentation_revision.wrapping_add(1);
        }
        self.assistant_markdown
            .retain(|index, _| active_indices.contains(index));
        self.rendered_assistant_markdown
            .retain(|index, _| active_indices.contains(index));

        self.prompts.extend(super::timeline::prompt_indices(
            entries,
            entries.len() - added,
        ));
        let mut first_hit = None;
        let mut searching = false;
        if let Some(find) = &mut self.find {
            let query = find.input.read(cx).value();
            searching = !query.trim().is_empty();
            let empty = find.hits.is_empty();
            refresh_tail(&mut find.hits, entries, added, &query);
            if empty {
                first_hit = find.current();
            }
        }
        {
            let s = &self.scroller;
            let follow = s.is_following_tail();
            if added > 0 {
                let end = s.item_count();
                s.splice(end..end, added);
                // The previous tail loses bottom padding and can gain a group header.
                if let Some(previous) = entries.len().checked_sub(added + 1) {
                    s.remeasure_items(previous..previous + 1);
                }
            } else if let Some(last) = entries.len().checked_sub(1) {
                s.remeasure_items(last..last + 1);
            }
            if let Some(i) = first_hit {
                if matches!(entries[i], Entry::Tool { .. }) {
                    let start = super::tool_group_start(entries, i);
                    let (count, _) = super::group_summary(&entries[start..]);
                    if self.tool_groups.insert(start) {
                        s.remeasure_items(start..start + count);
                    }
                    if self.expanded.insert(i) {
                        s.remeasure_items(i..i + 1);
                    }
                }
                self.jump_to(i, false);
            } else if follow && !searching {
                s.scroll_to_end();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, matches, refresh_tail};

    #[test]
    fn finds_each_matching_row_once_including_tool_output() {
        let entries = super::super::example();
        assert!(matches(&entries, "  ").is_empty());
        assert_eq!(matches(&entries, " ReOpEn HeLm ").first(), Some(&0));
        assert_eq!(
            matches(&entries, "cargo.toml")
                .iter()
                .filter(|&&i| i == 1)
                .count(),
            1
        );
        assert_eq!(matches(&entries, "+22 −5").first(), Some(&2));
        assert!(matches(&entries, "10:28").is_empty());
    }

    #[test]
    fn streaming_refresh_updates_only_tail_and_keeps_order() {
        let reply = |s: &str| Entry::Assistant {
            detail: String::new(),
            markdown: s.into(),
        };
        let mut entries = vec![reply("Écho"), reply("éc")];
        let mut hits = matches(&entries, "écho");
        assert_eq!(hits, [0]);
        entries[1] = reply("écho");
        entries.push(reply("écho"));
        refresh_tail(&mut hits, &entries, 1, "écho");
        refresh_tail(&mut hits, &entries, 0, "écho");
        assert_eq!(hits, [0, 1, 2]);
    }
}
