mod find;
mod progress;
mod scrolling;
pub(super) use progress::TurnProgress;
mod timeline;
use super::*;
use gpui_kit::component::{
    Disableable,
    clipboard::Clipboard,
    text::{TextView, TextViewStyle},
};
use helm_core::{Entry, ProviderKind, navigation::Activity};
use std::collections::{HashMap, HashSet};

use gpui_kit::base::text::TextViewState;

use composer::Composer;
use sidebar::ThreadKey;
pub(super) type Transcripts = HashMap<ThreadKey, TranscriptView>;

pub(super) struct TranscriptView {
    pub(super) composer: Composer,
    pub(super) progress: Option<Entity<TurnProgress>>,
    pub(super) scroller: ListState,
    prompts: Vec<usize>,
    wheel: scrolling::Wheel,
    expanded: HashSet<usize>,
    tool_groups: HashSet<usize>,
    find: Option<find::Find>,
    jump: Option<usize>,
    pub(super) example: Option<Vec<Entry>>,
    assistant_markdown: HashMap<usize, Entity<TextViewState>>,
    presentation_revision: u64,
    rendered_assistant_markdown: HashMap<usize, SharedString>,
}

impl Workspace {
    pub(super) fn quote_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::base::TextSelection;
        if w.has_active_dialog(cx) {
            return;
        }
        let Some((key, _)) = self.nav.selected_thread() else {
            return;
        };
        let Some(view) = self.transcripts.get(&key) else {
            return;
        };
        let example = view.example.is_some();
        let selected = TextSelection::selected_text(w, cx);
        if selected.trim().is_empty() {
            w.push_notification("Select message text before quoting", cx);
            return;
        }
        self.quote_message(key, example, "Selection", selected, w, cx);
        TextSelection::clear(w, cx);
    }

    pub(super) fn conversation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((key, thread)) = self.nav.selected_thread() else {
            let has_project = self.nav.current().project().is_some();
            let (title, hint, label, keys) = if has_project {
                (
                    "Start a conversation",
                    "Choose a thread in the sidebar or create one for this project.",
                    "New thread",
                    "Ctrl+N",
                )
            } else {
                (
                    "Open a project",
                    "Choose a trusted local folder to start working with an agent.",
                    "Add project",
                    "Ctrl+O",
                )
            };
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p(px(20.))
                .gap(px(10.))
                .child(
                    img(ImageSource::Resource(Resource::Embedded("helm.png".into()))).size(px(36.)),
                )
                .child(
                    div()
                        .text_size(theme::scaled(17.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(div().text_color(cx.theme().muted_foreground).child(hint))
                .child(
                    Button::new("get-started")
                        .child(shortcut(label, keys, cx))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if has_project {
                                this.new_thread(w, cx)
                            } else {
                                this.show(Panel::Project, w, cx)
                            }
                        })),
                )
                .into_any_element();
        };
        let activity = self.activity(key);
        let view = self
            .transcripts
            .entry(key)
            .or_insert_with(|| TranscriptView {
                progress: None,
                composer: Composer::new(key, thread.draft.clone(), window, cx),
                scroller: scrolling::list_state(thread.entries.len()),
                prompts: timeline::prompt_indices(&thread.entries, 0).collect(),
                wheel: Default::default(),
                expanded: HashSet::new(),
                tool_groups: HashSet::new(),
                find: None,
                jump: None,
                example: None,
                assistant_markdown: HashMap::new(),
                presentation_revision: 0,
                rendered_assistant_markdown: HashMap::new(),
            });
        let preview = view.example.is_some();
        let count = view.example.as_ref().unwrap_or(&thread.entries).len();
        let scroller = view.scroller.clone();
        let provider = match if preview {
            ProviderKind::Codex
        } else {
            thread.provider
        } {
            ProviderKind::Codex => "Codex",
            ProviderKind::OpenCode => "OpenCode",
        };
        let c = &cx.theme().colors;
        let (status, color) = match activity {
            Activity::Idle => ("Idle", c.muted_foreground),
            Activity::Running => ("Running", c.primary),
            Activity::Completed => ("Completed", c.success),
            Activity::Failed => ("Failed", c.danger),
            Activity::Waiting => ("Waiting", c.warning),
        };
        let title = if preview {
            "Restore conversations after restart".to_owned()
        } else {
            thread.title.clone()
        };
        let header = h_flex()
            .flex_shrink_0()
            .mx(px(24.))
            .h(px(60.))
            .gap(px(8.))
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(theme::scaled(15.))
                    .child(title),
            )
            .when_some(thread.usage.as_ref().filter(|_| !preview), |row, usage| {
                let mut label = format!("{} in · {} out", usage.input, usage.output);
                if let Some((used, limit)) = usage.context {
                    label.push_str(&format!(
                        " · {:.0}% context",
                        used as f64 * 100.0 / limit as f64
                    ));
                }
                if let Some(cost) = usage.cost_usd {
                    label.push_str(&format!(" · ${cost:.4}"));
                }
                let mut detail = format!(
                    "Session tokens\n{} input · {} output\nCache read {} · write {}",
                    usage.input, usage.output, usage.cache_read, usage.cache_write
                );
                if let Some((used, limit)) = usage.context {
                    detail.push_str(&format!("\nContext {used} / {limit}"));
                }
                row.child(
                    Button::new("session-usage")
                        .compact()
                        .ghost()
                        .label(label)
                        .tooltip(detail),
                )
            })
            .child(
                div()
                    .rounded(theme::BADGE_RADIUS)
                    .px(px(7.))
                    .py(px(3.))
                    .bg(c.muted)
                    .text_color(color)
                    .child(format!("{provider} · {status}")),
            )
            .when(count > 0, |row| {
                row.child(
                    Button::new("find-conversation")
                        .compact()
                        .ghost()
                        .icon(IconName::Search)
                        .tooltip("Find in conversation (Ctrl+F)")
                        .on_click(cx.listener(|s, _, w, cx| s.open_find(w, cx))),
                )
            })
            .when(preview, |row| {
                row.child(
                    close_button("close-example", cx)
                        .tooltip("Close example")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let view = this.transcripts.get_mut(&key).unwrap();
                            view.example = None;
                            view.find = None;
                            view.composer.close_example();
                            view.expanded.clear();
                            view.tool_groups.clear();
                            view.jump = None;
                            view.prompts.clear();
                            view.reset_scroll(0);
                            cx.notify();
                        })),
                )
            });
        let bar = view
            .find
            .as_ref()
            .map(|f| f.bar(key, cx).into_any_element());
        let footer = self.composer(key, cx);
        let pane = v_flex().size_full().child(header);
        if self.transcripts[&key].composer.draft.expanded {
            return pane.child(footer).into_any_element();
        }
        if count == 0 {
            return pane
                .child(
                    v_flex()
                        .flex_1()
                        .justify_center()
                        .items_center()
                        .gap(px(12.))
                        .text_color(c.muted_foreground)
                        .child(div().text_color(c.foreground).font_weight(FontWeight::MEDIUM).child(format!("Ask {provider} about this project")))
                        .child("Type a prompt below. Use @ to include a file or Ctrl+M to choose a model.")
                        .child(
                            Button::new("example")
                                .label("Explore a sample chat offline")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let view = this.transcripts.get_mut(&key).unwrap();
                                    let entries = example();
                                    view.composer.open_example(key, window, cx);
                                    view.prompts = timeline::prompt_indices(&entries, 0).collect();
                                    view.reset_scroll(entries.len());
                                    view.example = Some(entries);
                                    cx.notify();
                                })),
                        ),
                )
                .child(footer)
                .into_any_element();
        }
        let pane = pane.children(bar);
        pane.child(
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h_0()
                .child(scrolling::viewport(scroller, key, provider, cx))
                .child(self.timeline_rail(key, window, cx)),
        )
        .child(footer)
        .into_any_element()
    }
}

fn turn_usage(t: helm_core::provider::TurnTokens) -> String {
    let mut label = format!("{} in · {} out tokens", t.input, t.output);
    if let Some(cost) = t.cost_microusd {
        let digits = if cost.is_multiple_of(10_000) { 2 } else { 6 };
        label.push_str(&format!(" · ${:.*}", digits, cost as f64 / 1_000_000.));
    }
    label
}

fn transcript_row(
    workspace: &Entity<Workspace>,
    key: ThreadKey,
    provider: &'static str,
    i: usize,
    reveal: f32,
    cx: &App,
) -> Div {
    let this = workspace.read(cx);
    let show_times = this.nav.show_times();
    let view = &this.transcripts[&key];
    let entries = view
        .example
        .as_ref()
        .unwrap_or(&this.nav.thread_at(key).entries);
    let font = 15. + f32::from(this.nav.font_delta);
    let selected = view
        .find
        .as_ref()
        .and_then(find::Find::current)
        .or(view.jump)
        == Some(i);
    if matches!(entries[i], Entry::Tool { .. }) {
        let first = tool_group_start(entries, i);
        if i != first && !view.tool_groups.contains(&first) {
            return div().h(px(0.));
        }
    }
    let mut is_tail = i + 1 == entries.len();
    let row = match &entries[i] {
        Entry::Summary(text) => v_flex()
            .border_l_2()
            .border_color(cx.theme().border)
            .pl(px(10.))
            .text_color(cx.theme().muted_foreground)
            .text_size(theme::scaled(13.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Reasoning summary"),
            )
            .child(
                gpui_kit::component::label::Label::new(text.clone())
                    .id(("summary", i))
                    .selectable(true),
            )
            .into_any_element(),
        Entry::User {
            detail,
            text,
            tokens,
        } => message(
            if show_times { detail } else { "" },
            div()
                .min_w_0()
                .px(px(14.))
                .py(px(9.))
                .rounded(px(14.))
                .bg(cx.theme().muted)
                .child(
                    gpui_kit::component::label::Label::new(text.clone())
                        .id(("prompt-text", i))
                        .selectable(true),
                ),
            false,
            {
                let owner = workspace.clone();
                let example = view.example.is_some();
                let enabled = this.can_edit_message(key, cx);
                h_flex()
                    .gap(px(4.))
                    .when_some(*tokens, |row, t| row.child(turn_usage(t)))
                    .child(
                        Button::new(("edit-message", i))
                            .ghost()
                            .compact()
                            .icon(gpui_kit::assets::IconName::Pencil)
                            .disabled(!enabled)
                            .tooltip(if enabled {
                                "Edit as a new prompt"
                            } else {
                                "Finish your current draft first"
                            })
                            .on_click(move |_, w, cx| {
                                owner.update(cx, |this, cx| {
                                    this.edit_message(key, i, example, w, cx)
                                });
                            }),
                    )
                    .child(reply_button(workspace, key, i, "You", example))
                    .when(!example, |row| {
                        row.child(bookmark_button(workspace, key, i, cx))
                            .child(fork_button(workspace, key, i))
                    })
                    .child(copy_message(i, text))
            },
            cx,
        ),
        Entry::Assistant { detail, markdown } => message(
            if show_times { detail } else { "" },
            if let Some(state) = view.assistant_markdown.get(&i) {
                TextView::new(state)
                    .style(TextViewStyle {
                        highlight_theme: cx.theme().highlight_theme.clone(),
                        ..Default::default()
                    })
                    .selectable(true)
                    .scrollable(false)
                    .code_block_actions(|block, _, _| {
                        Clipboard::new("copy-code")
                            .value(block.code())
                            .tooltip("Copy code")
                    })
                    .into_any_element()
            } else {
                TextView::markdown(("reply", i), markdown.as_str())
                    .style(TextViewStyle {
                        highlight_theme: cx.theme().highlight_theme.clone(),
                        ..Default::default()
                    })
                    .selectable(true)
                    .scrollable(false)
                    .code_block_actions(|block, _, _| {
                        Clipboard::new("copy-code")
                            .value(block.code())
                            .tooltip("Copy code")
                    })
                    .into_any_element()
            },
            true,
            h_flex()
                .gap(px(4.))
                .when(
                    i + 1 == entries.len()
                        && this.activity(key) == Activity::Completed
                        && this.repeatable(key).is_some(),
                    |row| {
                        let owner = workspace.clone();
                        row.child(
                            Button::new("regenerate")
                                .compact()
                                .ghost()
                                .label("Regenerate")
                                .disabled(this.project_busy(key))
                                .on_click(move |_, w, cx| {
                                    owner.update(cx, |s, cx| s.confirm_repeat(key, w, cx))
                                }),
                        )
                    },
                )
                .child(reply_button(
                    workspace,
                    key,
                    i,
                    provider,
                    view.example.is_some(),
                ))
                .when(view.example.is_none(), |row| {
                    row.child(bookmark_button(workspace, key, i, cx))
                        .child(fork_button(workspace, key, i))
                })
                .child(copy_message(i, markdown)),
            cx,
        ),
        Entry::Tool {
            summary,
            detail,
            output,
            exit_code,
            failed,
        } => {
            let open = view.expanded.contains(&i);
            let group_start = tool_group_start(entries, i);
            let group_open = view.tool_groups.contains(&group_start);
            let owner = workspace.clone();
            let call = tool(
                i,
                summary,
                detail,
                output,
                (*exit_code, *failed),
                (open, reveal),
                cx,
            )
            .on_click(move |_, _, cx| {
                owner.update(cx, |this, cx| {
                    let state = this.transcripts.get_mut(&key).unwrap();
                    if !state.expanded.insert(i) {
                        state.expanded.remove(&i);
                    }
                    state.scroller.remeasure_items(i..i + 1);
                    cx.notify();
                })
            });
            let first = i == group_start;
            let last = !group_open || !matches!(entries.get(i + 1), Some(Entry::Tool { .. }));
            if last {
                is_tail = visible_tail(entries, &view.tool_groups) == Some(i);
            }
            let colors = &cx.theme().colors;
            v_flex()
                .border_x_1()
                .border_t_1()
                .border_color(colors.border)
                .when(first, |d| d.rounded_t(theme::CONTROL_RADIUS))
                .when(last, |d| d.rounded_b(theme::CONTROL_RADIUS).border_b_1())
                .bg(if selected {
                    colors.primary.opacity(0.16)
                } else {
                    colors.sidebar
                })
                .when(first, |d| {
                    let (count, failures) = group_summary(&entries[i..]);
                    let range = i..i + count;
                    let owner = workspace.clone();
                    d.child(
                        h_flex()
                            .gap(px(10.))
                            .px(px(10.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(colors.border)
                            .text_size(theme::scaled(12.))
                            .text_color(colors.muted_foreground)
                            .child(
                                Button::new(("toggle-tool-group", i))
                                    .compact()
                                    .ghost()
                                    .icon(if group_open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .label(format!(
                                        "{count} tool call{}",
                                        if count == 1 { "" } else { "s" }
                                    ))
                                    .tooltip(if group_open {
                                        "Hide tool calls"
                                    } else {
                                        "Show tool calls"
                                    })
                                    .on_click(move |_, _, cx| {
                                        owner.update(cx, |this, cx| {
                                            let state = this.transcripts.get_mut(&key).unwrap();
                                            if !state.tool_groups.insert(i) {
                                                state.tool_groups.remove(&i);
                                            }
                                            state.scroller.remeasure_items(range.clone());
                                            cx.notify();
                                        })
                                    }),
                            )
                            .when(failures > 0, |row| {
                                row.child(
                                    div()
                                        .text_color(colors.danger)
                                        .child(format!("{failures} failed")),
                                )
                            })
                            .child(div().flex_1()),
                    )
                })
                .when(group_open, |d| d.child(call))
                .into_any_element()
        }
    };
    div()
        .pt(px(
            if i > 0
                && matches!(entries[i - 1], Entry::Tool { .. })
                && matches!(entries[i], Entry::Tool { .. })
            {
                0.
            } else {
                16.
            },
        ))
        .when(is_tail, |d| d.pb(px(20.)))
        .when(!matches!(entries[i], Entry::Tool { .. }), |d| {
            d.text_size(theme::scaled(font))
                .line_height(theme::scaled(font + 8.))
        })
        .when(selected, |d| {
            d.bg(cx.theme().primary.opacity(0.12))
                .rounded(theme::CONTROL_RADIUS)
        })
        .child(row)
        .when(is_tail && view.example.is_none(), |d| {
            d.children(view.progress.clone())
        })
}

fn bookmark_button(workspace: &Entity<Workspace>, key: ThreadKey, i: usize, cx: &App) -> Button {
    let marked = workspace.read(cx).nav.thread_at(key).bookmarks.contains(&i);
    let owner = workspace.clone();
    Button::new(("bookmark", i))
        .compact()
        .ghost()
        .label(if marked { "★" } else { "☆" })
        .tooltip(if marked {
            "Remove bookmark"
        } else {
            "Bookmark message"
        })
        .on_click(move |_, _, cx| {
            owner.update(cx, |s, cx| {
                let thread = s.nav.thread_mut(key);
                if i >= thread.entries.len() {
                    return;
                }
                if !thread.bookmarks.insert(i) {
                    thread.bookmarks.remove(&i);
                }
                s.save_session();
                cx.notify();
            })
        })
}

fn fork_button(workspace: &Entity<Workspace>, key: ThreadKey, index: usize) -> Button {
    let owner = workspace.clone();
    Button::new(("fork-message", index))
        .compact()
        .ghost()
        .icon(gpui_kit::assets::IconName::GitFork)
        .tooltip("Fork thread through this message")
        .on_click(move |_, w, cx| {
            owner.update(cx, |s, cx| s.fork_dialog(key, Some(index + 1), w, cx))
        })
}

fn reply_button(
    workspace: &Entity<Workspace>,
    key: ThreadKey,
    i: usize,
    author: &'static str,
    example: bool,
) -> Button {
    let owner = workspace.clone();
    Button::new(("reply-to", i))
        .ghost()
        .compact()
        .label("Reply")
        .tooltip("Reply to the full message, or select text and press Ctrl+Shift+R")
        .on_click(move |_, w, cx| {
            owner.update(cx, |s, cx| {
                let Some(view) = s.transcripts.get(&key) else {
                    return;
                };
                let entries = view
                    .example
                    .as_ref()
                    .unwrap_or(&s.nav.thread_at(key).entries);
                let Some(Entry::User { text, .. } | Entry::Assistant { markdown: text, .. }) =
                    entries.get(i)
                else {
                    return;
                };
                s.quote_message(key, example, author, text.clone(), w, cx);
            })
        })
}

fn copy_message(i: usize, text: &str) -> impl IntoElement {
    Clipboard::new(("copy-message", i))
        .value(text.to_owned())
        .tooltip("Copy message")
}

fn message(
    detail: &str,
    body: impl IntoElement,
    assistant: bool,
    actions: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let c = &cx.theme().colors;
    let mut meta = h_flex()
        .text_size(theme::scaled(13.))
        .line_height(theme::scaled(20.))
        .gap(px(8.))
        .text_color(c.muted_foreground)
        .max_w(relative(1.))
        .when(!assistant, |row| row.justify_end())
        .invisible()
        .group_hover("chat-message", |d| d.visible());
    if !detail.is_empty() {
        meta = meta.child(div().min_w_0().truncate().child(detail.to_owned()));
    }
    let meta = meta.child(actions);
    let column = v_flex()
        .group("chat-message")
        .w_full()
        .min_w_0()
        .gap(px(4.));
    if assistant {
        // Keep full width for Markdown tables and scrollable code blocks.
        column.child(meta).child(body).into_any_element()
    } else {
        column
            .items_end()
            .child(meta)
            .child(div().max_w(relative(0.82)).min_w_0().child(body))
            .into_any_element()
    }
}

// Collapsed groups keep their virtual rows, but only the header can host progress.
fn visible_tail(entries: &[Entry], open_groups: &HashSet<usize>) -> Option<usize> {
    let last = entries.len().checked_sub(1)?;
    if matches!(entries[last], Entry::Tool { .. }) {
        let start = tool_group_start(entries, last);
        if !open_groups.contains(&start) {
            return Some(start);
        }
    }
    Some(last)
}

// Keep each call in its own virtual row so search, timeline and forks share indices.
pub(super) fn tool_group_start(entries: &[Entry], index: usize) -> usize {
    let mut start = index;
    while start > 0 && matches!(entries[start - 1], Entry::Tool { .. }) {
        start -= 1;
    }
    start
}

pub(super) fn group_summary(entries: &[Entry]) -> (usize, usize) {
    let mut count = 0;
    let mut failures = 0;
    for entry in entries {
        let Entry::Tool {
            failed, exit_code, ..
        } = entry
        else {
            break;
        };
        count += 1;
        failures += usize::from(*failed || exit_code.is_some_and(|n| n != 0));
    }
    (count, failures)
}

fn tool(
    i: usize,
    summary: &str,
    detail: &str,
    output: &str,
    (code, failed): (Option<i32>, bool),
    (open, reveal): (bool, f32),
    cx: &App,
) -> Stateful<Div> {
    let c = &cx.theme().colors;
    let failed = failed || code.is_some_and(|n| n != 0);
    v_flex()
        .id(("tool", i))
        .cursor_pointer()
        .hover(|s| s.bg(c.muted))
        .child(
            h_flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(7.))
                .child(
                    Icon::new(if failed {
                        IconName::Close
                    } else {
                        IconName::Check
                    })
                    .size(px(14.))
                    .text_color(if failed { c.danger } else { c.success }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(theme::CODE)
                        .child(summary.to_owned()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(c.muted_foreground)
                        .child(detail.to_owned()),
                )
                .when(!output.is_empty(), |row| {
                    row.child(
                        Clipboard::new(("copy-tool-output", i))
                            .value(output.to_owned())
                            .tooltip("Copy tool output")
                            .accessibility_label("Copy tool output"),
                    )
                })
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(14.)),
                ),
        )
        .when(reveal > 0., |d| {
            d.child(gpui_kit::base::MotionReveal::new(
                ("tool-body", i),
                reveal,
                v_flex()
                    .opacity(reveal)
                    .p(px(12.))
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(c.border)
                    .font_family(theme::CODE)
                    .child(
                        div()
                            .id(("tool-output", i))
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(output.to_owned()),
                    )
                    .when_some(code, |d, n| {
                        d.child(
                            div()
                                .text_color(if failed { c.danger } else { c.success })
                                .child(format!("Exit code {n}")),
                        )
                    })
                    .into_any_element(),
            ))
        })
}

fn example() -> Vec<Entry> {
    vec![
        Entry::User {
            tokens: None,
            detail: "10:28".into(),
            text: "Restore the last open thread when I reopen Helm. Keep the draft if the app closes.".into(),
        },
        Entry::Tool {
            summary: "Read 3 files".into(),
            detail: "crates/helm-db/src/lib.rs, crates/helm-core/src/lib.rs, Cargo.toml".into(),
            output: "crates/helm-db/src/lib.rs\ncrates/helm-core/src/lib.rs\nCargo.toml".into(),
            failed: false,
            exit_code: None,
        },
        Entry::Tool {
            summary: "Edited 2 files".into(),
            detail: "crates/helm-db/src/lib.rs, crates/helm-core/src/lib.rs".into(),
            output: "crates/helm-db/src/lib.rs     +22 −5\ncrates/helm-core/src/lib.rs   +12 −3".into(),
            failed: false,
            exit_code: None,
        },
        Entry::Assistant {
            detail: "10:30".into(),
            markdown: "I saved the active thread and draft in **one transaction**. If either write fails, the previous session stays intact.\n\n```rust\nlet tx = conn.transaction()?;\nsave_active_thread(&tx, thread_id)?;\nsave_draft(&tx, thread_id, draft)?;\ntx.commit()?;\n```".into(),
        },
        Entry::User {
            tokens: None,
            detail: "10:31".into(),
            text: "Run the recovery tests and check what happens if the draft write fails.".into(),
        },
    ]
}

pub(super) fn recovery_result() -> Vec<Entry> {
    vec![         Entry::Tool {
            summary: "Ran tests".into(),
            detail: "cargo test -p helm-db recovery".into(),
            output: "$ cargo test -p helm-db recovery\n\nrunning 3 tests\ntest recovery::restores_thread ... ok\ntest recovery::restores_draft ... ok\ntest recovery::rolls_back_failed_write ... ok\n\ntest result: ok. 3 passed, 0 failed".into(),
            failed: false,
            exit_code: Some(0),
        },
        Entry::Assistant {
            detail: "10:32".into(),
            markdown: "All **3 recovery tests** passed. The rollback test forces `save_draft` to fail, reopens the database, and checks that both the original thread and its draft are still selected.".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::{Entry, example, group_summary, tool_group_start, turn_usage};

    #[test]
    fn progress_follows_the_last_visible_row() {
        let entries = example();
        let mut open = super::HashSet::new();
        assert_eq!(super::visible_tail(&entries[..2], &open), Some(1));
        assert_eq!(super::visible_tail(&entries[..3], &open), Some(1));
        open.insert(1);
        assert_eq!(super::visible_tail(&entries[..3], &open), Some(2));
        open.clear();
        assert_eq!(super::visible_tail(&entries[..4], &open), Some(3));
    }

    #[test]
    fn usage_label_shows_free_and_subcent_turns_only_when_reported() {
        let label = |cost_microusd| {
            turn_usage(helm_core::provider::TurnTokens {
                input: 3,
                output: 1,
                cost_microusd,
            })
        };
        assert_eq!(label(None), "3 in · 1 out tokens");
        assert_eq!(label(Some(0)), "3 in · 1 out tokens · $0.00");
        assert_eq!(label(Some(123)), "3 in · 1 out tokens · $0.000123");
    }

    #[test]
    fn stops_at_messages_and_counts_each_failed_call_once() {
        let mut entries = example();
        let Entry::Tool {
            exit_code, failed, ..
        } = &mut entries[1]
        else {
            unreachable!()
        };
        *exit_code = Some(1);
        *failed = true;
        entries.push(entries[1].clone());
        assert_eq!(group_summary(&entries[1..]), (2, 1));
        assert_eq!(group_summary(&entries[2..]), (1, 0));
        assert_eq!(group_summary(&entries), (0, 0));
        assert_eq!(tool_group_start(&entries, 1), 1);
        assert_eq!(tool_group_start(&entries, 2), 1);
        assert_eq!(tool_group_start(&entries, 0), 0);
    }
}
