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

const TICK_HEIGHT: f32 = 6.;
const RAIL_WIDTH: f32 = 32.;
pub(super) const CHAT_INSET: f32 = RAIL_WIDTH + 10.;

fn tick_width(tick: usize, hovered: Option<usize>) -> f32 {
    match hovered.map(|index| tick.abs_diff(index)) {
        Some(0) => 24.,
        Some(1) => 16.,
        Some(2) => 10.,
        _ => 8.,
    }
}

struct Preview {
    tick: usize,
    prompt: SharedString,
    reply: Option<SharedString>,
}

impl Preview {
    fn card(&self, cx: &App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        deferred(
            anchored()
                .anchor(Anchor::LeftCenter)
                .offset(point(px(CHAT_INSET), px(TICK_HEIGHT / 2.)))
                .snap_to_window_with_margin(px(8.))
                .child(
                    v_flex()
                        .w(px(320.))
                        .p(px(12.))
                        .gap(px(4.))
                        .rounded(px(12.))
                        .shadow_lg()
                        .bg(colors.popover)
                        .border_1()
                        .border_color(colors.border)
                        .text_size(theme::scaled(13.))
                        .text_color(colors.popover_foreground)
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(self.prompt.clone()),
                        )
                        .when_some(self.reply.clone(), |card, text| {
                            card.child(
                                div()
                                    .text_color(colors.muted_foreground)
                                    .text_ellipsis()
                                    .line_clamp(3)
                                    .child(text),
                            )
                        }),
                ),
        )
    }
}

pub(super) fn prompt_indices(entries: &[Entry], start: usize) -> impl Iterator<Item = usize> + '_ {
    entries[start..]
        .iter()
        .enumerate()
        .filter_map(move |(i, entry)| matches!(entry, Entry::User { .. }).then_some(start + i))
}

fn preview_text(turn: &[Entry]) -> Option<(String, Option<String>)> {
    let (Entry::User { text, .. }, rest) = turn.split_first()? else {
        return None;
    };
    let prompt = text
        .chars()
        .take(512)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let reply = rest
        .iter()
        .rev()
        .find_map(|entry| match entry {
            Entry::Assistant { markdown, .. } if !markdown.trim().is_empty() => Some(markdown),
            _ => None,
        })
        .map(|markdown| {
            // Only parse a bounded prefix, and only when the pointer enters this tick.
            let prefix = markdown.chars().take(2048).collect::<String>();
            let plain = match markdown::to_mdast(&prefix, &markdown::ParseOptions::default()) {
                Ok(markdown::mdast::Node::Root(root)) => root
                    .children
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => prefix,
            };
            plain.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .filter(|s| !s.is_empty());
    Some((prompt, reply))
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
        let mut expand = false;
        if matches!(entry, Entry::Tool { .. }) {
            let start = super::tool_group_start(entries, i);
            let (count, _) = super::group_summary(&entries[start..]);
            if view.tool_groups.insert(start) {
                view.scroller.remeasure_items(start..start + count);
            }
            expand = view.expanded.insert(i);
        }
        view.jump_to(i, expand);
        cx.notify();
    }

    fn timeline_preview(
        &self,
        key: ThreadKey,
        example: bool,
        tick: usize,
    ) -> Option<(String, Option<String>)> {
        let (selected, thread) = self.nav.selected_thread()?;
        let view = self.transcripts.get(&key)?;
        if key != selected || example != view.example.is_some() {
            return None;
        }
        let entries = view.example.as_deref().unwrap_or(&thread.entries);
        let start = *view.prompts.get(tick)?;
        let end = view.prompts.get(tick + 1).copied().unwrap_or(entries.len());
        preview_text(entries.get(start..end)?)
    }

    pub(super) fn timeline_rail(
        &self,
        key: ThreadKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use gpui_kit::base::{Transition, transition};
        let example = self.transcripts[&key].example.is_some();
        let count = self.transcripts[&key].prompts.len();
        let owner = cx.entity();
        let id = SharedString::from(format!("timeline-{key:?}-{example}"));
        let hover = window.use_keyed_state(id.clone(), cx, |_, _| None::<Preview>);
        let ticks = uniform_list(id, count, move |range, window, cx| {
            let hovered = hover.read(cx).as_ref().map(|p| p.tick);
            let motion = Transition::new(std::time::Duration::from_millis(150));
            range
                .map(|tick| {
                    let ws = owner.read(cx);
                    let view = &ws.transcripts[&key];
                    let thread = ws.nav.thread_at(key);
                    let i = view.prompts[tick];
                    let end = view.prompts.get(tick + 1).copied().unwrap_or(usize::MAX);
                    let marked = !example && thread.bookmarks.range(i..end).next().is_some();
                    let active = view.jump.is_some_and(|j| (i..end).contains(&j));
                    let visible = view
                        .scroller
                        .bounds_for_item(i)
                        .is_some_and(|bounds| bounds.intersects(&view.scroller.viewport_bounds()));
                    let width = transition(
                        ElementId::from(("tick-width", tick)),
                        tick_width(tick, hovered),
                        motion.clone(),
                        window,
                        cx,
                    );
                    let opacity = transition(
                        ElementId::from(("tick-opacity", tick)),
                        if marked || active || hovered == Some(tick) {
                            1_f32
                        } else if visible {
                            0.65
                        } else {
                            0.25
                        },
                        motion.clone(),
                        window,
                        cx,
                    );
                    let colors = &cx.theme().colors;
                    let color = if marked {
                        colors.warning
                    } else if active {
                        colors.primary
                    } else {
                        colors.foreground
                    };
                    let target = owner.clone();
                    let source = owner.clone();
                    let state = hover.clone();
                    div()
                        .id(("timeline-tick", i))
                        .w_full()
                        .h(px(TICK_HEIGHT))
                        .cursor_pointer()
                        .child(
                            div()
                                .absolute()
                                .left(px(6.))
                                .top(px(2.))
                                .h(px(2.))
                                .rounded(px(1.))
                                .w(px(width))
                                .bg(color.opacity(opacity)),
                        )
                        .when_some(
                            hover.read(cx).as_ref().filter(|p| p.tick == tick),
                            |row, preview| row.child(preview.card(cx)),
                        )
                        .on_hover(move |inside, _, cx| {
                            state.update(cx, |current, cx| {
                                if *inside {
                                    *current = source
                                        .read(cx)
                                        .timeline_preview(key, example, tick)
                                        .map(|(prompt, reply)| Preview {
                                            tick,
                                            prompt: prompt.into(),
                                            reply: reply.map(Into::into),
                                        });
                                } else if current.as_ref().is_some_and(|p| p.tick == tick) {
                                    *current = None;
                                } else {
                                    return;
                                }
                                cx.notify();
                            });
                        })
                        .on_click(move |_, _, cx| {
                            target.update(cx, |s, cx| s.jump_to_entry(key, example, i, cx))
                        })
                })
                .collect()
        })
        .size_full();
        div()
            .absolute()
            .left_0()
            .top(px(16.))
            .bottom(px(16.))
            .w(px(RAIL_WIDTH))
            .flex()
            .flex_col()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .h(px(count as f32 * TICK_HEIGHT))
                    .min_h_0()
                    .max_h_full()
                    .child(ticks),
            )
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
    use super::{Entry, preview_text, prompt_indices, summary};

    #[test]
    fn hovered_tick_expands_with_symmetric_neighbors_and_clearance() {
        let widths: Vec<_> = (0..7).map(|i| super::tick_width(i, Some(3))).collect();
        assert_eq!(widths, [8., 10., 16., 24., 16., 10., 8.]);
        assert_eq!(super::tick_width(0, None), 8.);
        assert!(widths[3] + 6. < super::CHAT_INSET);
    }

    #[test]
    fn one_tick_per_prompt_even_with_tools_and_pending_replies() {
        let mut entries = super::super::example();
        let mut ticks: Vec<_> = prompt_indices(&entries, 0).collect();
        assert_eq!(ticks, [0, 4]);
        let (prompt, reply) = preview_text(&entries[4..]).unwrap();
        assert!(prompt.starts_with("Run the recovery tests"));
        assert_eq!(reply, None);
        let start = entries.len();
        entries.extend(super::super::recovery_result());
        ticks.extend(prompt_indices(&entries, start));
        assert_eq!(ticks, [0, 4]);
        assert!(
            preview_text(&entries[4..])
                .unwrap()
                .1
                .unwrap()
                .starts_with("All 3 recovery tests passed.")
        );
    }

    #[test]
    fn hover_only_includes_the_prompt_and_final_nonempty_reply() {
        let reply = |s: &str| Entry::Assistant {
            detail: "timestamp".into(),
            markdown: s.into(),
        };
        let entries = [
            Entry::User {
                text: "hello\nα".into(),
                detail: "model".into(),
                tokens: None,
            },
            reply("working"),
            Entry::Summary("summary".into()),
            reply("**done** with [this](https://example.org)"),
            reply(" "),
        ];
        assert_eq!(
            preview_text(&entries),
            Some(("hello α".into(), Some("done with this".into())))
        );
    }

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
