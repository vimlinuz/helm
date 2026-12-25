mod settings;
use super::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable,
    input::{Input, InputEvent, InputState},
};
use helm_core::{
    ProviderKind::{self, Codex, OpenCode},
    provider::Model,
};
use sidebar::ThreadKey;
use std::{collections::HashSet, time::SystemTime};

pub(super) type Choice = (ProviderKind, String);
const TABS: [&str; 4] = ["Favorites", "Recent", "Codex", "OpenCode"];
fn index(kind: ProviderKind) -> usize {
    usize::from(kind == OpenCode)
}
fn provider(kind: ProviderKind) -> &'static str {
    TABS[2 + index(kind)]
}
fn title(id: &str) -> String {
    match id {
        "" => "Provider default".into(),
        "opencode/big-pickle" => "Big Pickle".into(),
        _ => id.split_once('/').map_or(id, |(_, s)| s).to_owned(),
    }
}
fn matches_query(text: &str, q: &str) -> bool {
    let mut chars = text.chars().flat_map(char::to_lowercase);
    q.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .all(|c| chars.any(|t| t == c))
}
pub(super) struct Picker {
    key: ThreadKey,
    tab: usize,
    search: Entity<InputState>,
    scroll: ScrollHandle,
    cursor: usize,
    collapsed: HashSet<String>,
    info: Option<Choice>,
}
impl Picker {
    fn reset(&mut self) {
        self.cursor = 0;
        self.info = None;
        self.scroll.set_offset(Point::default());
    }
}
struct Row {
    choice: Choice,
    group: String,
    disabled: bool,
}
fn allowed(locked: bool, current: ProviderKind, next: ProviderKind) -> bool {
    !locked || current == next
}

impl Workspace {
    pub(super) fn apply_model_defaults(&mut self) {
        let Some((key, _)) = self.nav.selected_thread() else {
            return;
        };
        let p = &self.nav.prefs;
        let (kind, model) = p
            .recent
            .first()
            .filter(|_| p.remember)
            .map(|(k, id, _)| (*k, id.clone()))
            .unwrap_or_else(|| {
                if p.prefer_opencode {
                    (OpenCode, self.nav.opencode_model.clone())
                } else {
                    (Codex, p.codex_model.clone())
                }
            });
        let effort = if kind == Codex && model == p.codex_model {
            p.codex_effort.clone()
        } else {
            None
        };
        let thread = self.nav.thread_mut(key);
        thread.provider = kind;
        thread.model = model;
        thread.effort = effort;
    }
    fn model(&self, choice: &Choice) -> Option<&Model> {
        self.health[index(choice.0)]
            .as_ref()?
            .models
            .iter()
            .find(|m| m.id == choice.1)
    }
    fn name(&self, choice: &Choice) -> String {
        self.model(choice)
            .map(|m| m.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| title(&choice.1))
    }
    pub(super) fn toggle_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((key, t)) = self.nav.selected_thread() else {
            return;
        };
        if self.nav.panel == Some(Panel::Settings)
            || self.expanded
            || self
                .transcripts
                .get(&key)
                .is_none_or(|v| v.example.is_some())
        {
            return;
        }
        if self.picker.as_ref().is_some_and(|p| p.key == key) {
            self.dismiss_picker(w, cx);
            return;
        }
        let tab = 2 + index(t.provider);
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search models…"));
        cx.subscribe(&search, |s, input, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(p) = &mut s.picker
                && p.search == input
            {
                p.reset();
                if input.read(cx).value().is_empty()
                    && let Some(mut picker) = s.picker.take()
                {
                    s.focus_preferred(&mut picker);
                    s.picker = Some(picker);
                }
                cx.notify();
            }
        })
        .detach();
        search.update(cx, |i, cx| i.focus(w, cx));
        let mut picker = Picker {
            key,
            tab,
            search,
            scroll: ScrollHandle::new(),
            cursor: 0,
            collapsed: Default::default(),
            info: None,
        };
        self.focus_preferred(&mut picker);
        self.picker = Some(picker);
        cx.notify();
    }
    fn focus_preferred(&self, p: &mut Picker) {
        let t = self.nav.thread_at(p.key);
        let id = match p.tab {
            2 if t.provider != Codex => &self.nav.prefs.codex_model,
            3 if t.provider != OpenCode => &self.nav.opencode_model,
            2 | 3 => &t.model,
            _ => return,
        };
        let mut cursor = 0;
        let mut group = String::new();
        let mut headers = 0;
        for row in self.rows(p, "") {
            if p.collapsed.contains(&row.group) {
                continue;
            }
            if row.group != group {
                group = row.group;
                headers += 1;
            }
            if row.disabled {
                headers += 1;
                continue;
            }
            if row.choice.1 == *id {
                p.cursor = cursor;
                p.scroll.scroll_to_item(cursor + headers);
                break;
            }
            cursor += 1;
        }
    }
    fn dismiss_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.take()
            && let Some(v) = self.transcripts.get(&p.key)
        {
            v.composer.draft.input.update(cx, |i, cx| i.focus(w, cx));
        }
        cx.notify();
    }
    fn choose(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        self.select_model(p.key, choice, w, cx);
    }

    pub(super) fn select_model(
        &mut self,
        key: ThreadKey,
        choice: Choice,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((k, t)) = self.nav.selected_thread() else {
            return;
        };
        if key != k
            || self
                .transcripts
                .get(&key)
                .is_some_and(|v| v.example.is_some())
            || !allowed(!t.entries.is_empty(), t.provider, choice.0)
            || self.model(&choice).is_some_and(|m| m.disabled)
        {
            return;
        }
        let prefs = &mut self.nav.prefs;
        prefs
            .recent
            .retain(|(k, id, _)| (*k, id) != (choice.0, &choice.1));
        prefs
            .recent
            .insert(0, (choice.0, choice.1.clone(), SystemTime::now()));
        prefs.recent.truncate(20);
        let effort = if choice.0 == Codex && choice.1 == prefs.codex_model {
            prefs.codex_effort.clone()
        } else {
            None
        };
        let t = self.nav.thread_mut(key);
        if t.provider != choice.0 || t.model != choice.1 {
            if t.provider != choice.0 {
                t.permissions = Default::default();
            }
            (t.provider, t.model) = choice;
            t.effort = effort;
        }
        self.save_session();
        self.dismiss_picker(w, cx);
    }
    fn rows(&self, p: &Picker, q: &str) -> Vec<Row> {
        self.model_rows(p.key, p.tab, q)
    }

    pub(super) fn palette_models(&self, key: ThreadKey) -> Vec<(String, Choice)> {
        if self
            .transcripts
            .get(&key)
            .is_some_and(|v| v.example.is_some())
        {
            return Vec::new();
        }
        [2, 3]
            .into_iter()
            .flat_map(|tab| self.model_rows(key, tab, ""))
            .filter(|row| !row.disabled)
            .map(|row| {
                let choice = row.choice;
                let name = self.name(&choice);
                let mut label = format!("Model · {} · {name}", provider(choice.0));
                if !choice.1.is_empty() && choice.1 != name {
                    label.push_str(&format!(" · {}", choice.1));
                }
                (label, choice)
            })
            .collect()
    }

    fn model_rows(&self, key: ThreadKey, tab: usize, q: &str) -> Vec<Row> {
        let t = self.nav.thread_at(key);
        let prefs = &self.nav.prefs;
        let mut rows = vec![];
        let mut push = |choice: Choice, group: String| {
            let disabled = self.model(&choice).is_some_and(|m| m.disabled);
            if disabled && !prefs.show_disabled && tab >= 2 {
                return;
            }
            let locked = !allowed(!t.entries.is_empty(), t.provider, choice.0);
            if !q.is_empty()
                && !matches_query(
                    &format!("{} {} {}", provider(choice.0), choice.1, self.name(&choice)),
                    q,
                )
            {
                return;
            }
            rows.push(Row {
                choice,
                group,
                disabled: disabled || locked,
            });
        };
        if q.is_empty() && tab == 0 {
            for choice in &prefs.favorites {
                push(choice.clone(), "Pinned across providers".into());
            }
        } else if q.is_empty() && tab == 1 {
            for (kind, id, _) in &prefs.recent {
                push((*kind, id.clone()), "Recently selected".into());
            }
        } else {
            for kind in [Codex, OpenCode] {
                if q.is_empty() && tab != 2 + index(kind) {
                    continue;
                }
                if q.is_empty() {
                    push((kind, String::new()), String::new());
                    let saved = if kind == Codex {
                        &prefs.codex_model
                    } else {
                        &self.nav.opencode_model
                    };
                    if !saved.is_empty() && self.model(&(kind, saved.clone())).is_none() {
                        push((kind, saved.clone()), "Saved default".into());
                    }
                }
                if let Some(h) = &self.health[index(kind)] {
                    for m in &h.models {
                        let group = if kind == Codex {
                            "Codex models"
                        } else {
                            match m.id.split_once('/').map(|x| x.0) {
                                Some("opencode") => "OpenCode Zen",
                                Some("github-copilot") => "GitHub Copilot",
                                Some(s) => s,
                                None => "OpenCode",
                            }
                        };
                        push((kind, m.id.clone()), group.to_owned());
                    }
                }
            }
            rows.sort_by_key(|r| match r.group.as_str() {
                "" => (0, String::new()),
                "OpenCode Zen" => (1, String::new()),
                _ => (2, r.group.clone()),
            });
        }
        rows
    }
    pub(super) fn model_button(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let t = self.nav.thread_at(key);
        let example = self.transcripts[&key].example.is_some();
        let label = if example {
            "Example".into()
        } else if t.model.is_empty() {
            format!("{} default", provider(t.provider))
        } else {
            self.name(&(t.provider, t.model.clone()))
        };
        let c = &cx.theme().colors;
        let open = self.picker.as_ref().filter(|p| p.key == key);
        div()
            .relative()
            .when_some(open, |d, p| {
                d.child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomLeft)
                            .offset(point(px(0.), px(-8.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(self.picker_panel(p, cx)),
                    )
                    .with_priority(2),
                )
            })
            .child(
                Button::new("model-trigger")
                    .ghost()
                    .compact()
                    .disabled(example)
                    .tooltip(format!("{} · {}   Ctrl+M", provider(t.provider), t.model))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .text_color(if open.is_some() {
                                c.primary
                            } else {
                                c.foreground
                            })
                            .child(
                                Icon::new(if t.provider == Codex {
                                    IconName::Bot
                                } else {
                                    IconName::SquareTerminal
                                })
                                .size(px(14.)),
                            )
                            .child(div().max_w(px(190.)).truncate().child(label))
                            .child(Icon::new(IconName::ChevronDown).size(px(12.))),
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_picker(w, cx))),
            )
    }
    fn picker_panel(&self, p: &Picker, cx: &Context<Self>) -> impl IntoElement {
        let c = &cx.theme().colors;
        let t = self.nav.thread_at(p.key);
        let locked = !t.entries.is_empty();
        let mut rail = v_flex()
            .w(px(140.))
            .h_full()
            .rounded_l(theme::SURFACE_RADIUS)
            .p(theme::ROW_INSET)
            .gap(theme::CONTROL_GAP)
            .border_r_1()
            .border_color(c.border)
            .bg(c.sidebar);
        for (i, name) in TABS.iter().enumerate() {
            let kind = if i == 3 { OpenCode } else { Codex };
            let disabled = i >= 2 && !allowed(locked, t.provider, kind);
            let icon = [
                IconName::Star,
                IconName::Clock,
                IconName::Bot,
                IconName::SquareTerminal,
            ][i];
            rail = rail
                .when(i == 2, |d| d.child(div().h(px(1.)).my(px(5.)).bg(c.border)))
                .child(
                    Button::new(("picker-tab", i))
                        .ghost()
                        .disabled(disabled)
                        .w_full()
                        .when(p.tab == i, |b| {
                            b.bg(theme::row_selected(cx))
                                .font_weight(FontWeight::MEDIUM)
                        })
                        .tooltip(if disabled {
                            "Start a new thread to switch providers"
                        } else {
                            *name
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .gap(px(6.))
                                .child(Icon::new(icon).size(px(14.)))
                                .child(div().flex_1().min_w_0().child(*name))
                                .when(i >= 2, |d| {
                                    d.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(
                                        self.health[index(kind)].as_ref().map_or(
                                            c.muted_foreground,
                                            |h| {
                                                if h.ready { c.success } else { c.warning }
                                            },
                                        ),
                                    ))
                                }),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(mut p) = s.picker.take() {
                                p.tab = i;
                                p.reset();
                                p.search.update(cx, |input, cx| {
                                    input.set_value("", w, cx);
                                    input.focus(w, cx);
                                });
                                s.focus_preferred(&mut p);
                                s.picker = Some(p);
                                cx.notify();
                            }
                        })),
                );
        }
        rail = rail.child(div().flex_1()).child(
            Button::new("model-settings")
                .ghost()
                .compact()
                .icon(IconName::Settings)
                .label("Settings")
                .on_click(cx.listener(|s, _, w, cx| {
                    s.picker = None;
                    s.show(Panel::Settings, w, cx);
                })),
        );
        let q = p.search.read(cx).value().trim().to_string();
        let rows = self.rows(p, &q);
        let mut list = v_flex()
            .id("model-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&p.scroll)
            .p(theme::ROW_INSET);
        let mut group = None;
        let mut targets = Vec::new();
        let mut position = 0;
        for (i, row) in rows.iter().enumerate() {
            let closed = q.is_empty() && p.collapsed.contains(&row.group);
            if !row.group.is_empty() && group != Some(&row.group) {
                group = Some(&row.group);
                let name = row.group.clone();
                let count = rows[i..].iter().take_while(|r| r.group == name).count();
                list = list.child(
                    h_flex()
                        .id(("group", i))
                        .flex_shrink_0()
                        .h(px(29.))
                        .px(theme::ROW_INSET)
                        .gap(theme::CONTROL_GAP)
                        .text_size(theme::scaled(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.muted_foreground)
                        .when(q.is_empty(), |d| {
                            d.cursor_pointer()
                                .child(
                                    Icon::new(if closed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size(px(12.)),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.picker {
                                        if !p.collapsed.remove(&name) {
                                            p.collapsed.insert(name.clone());
                                        }
                                        p.cursor = 0;
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(div().flex_1().truncate().child(row.group.to_uppercase()))
                        .child(theme::badge(
                            count.to_string(),
                            c.muted_foreground,
                            c.muted_foreground,
                        )),
                );
                position += 1;
            }
            if closed {
                continue;
            }
            let focus = !row.disabled && targets.len() == p.cursor;
            if !row.disabled {
                targets.push((position, row.choice.clone()));
            }
            list = list.child(self.model_row(p, i, row, focus, cx));
            position += 1;
        }
        if rows.is_empty() {
            let message = if !q.is_empty() {
                "No models found"
            } else if p.tab == 0 {
                "Star a model to keep it here."
            } else {
                "No recent selections"
            };
            list = list.child(theme::empty_state(message, cx));
        }
        let kind = if p.tab == 3 {
            OpenCode
        } else if p.tab == 2 {
            Codex
        } else {
            t.provider
        };
        let h = self.health[index(kind)].as_ref();
        let status = if locked {
            format!("{} locked · New thread to switch", provider(t.provider))
        } else {
            format!(
                "{} · {}",
                provider(kind),
                h.map_or("Discovering models…", |h| {
                    if h.ready && h.models.is_empty() {
                        "No models found"
                    } else {
                        h.status
                    }
                })
            )
        };
        let valid = !q.is_empty()
            && !q.contains(char::is_whitespace)
            && (kind == Codex
                || q.split_once('/')
                    .is_some_and(|(p, id)| !p.is_empty() && !id.is_empty()))
            && !self.model(&(kind, q.clone())).is_some_and(|m| m.disabled);
        let custom = q.clone();
        let right = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .p(theme::ROW_INSET)
                    .border_b_1()
                    .border_color(c.border)
                    .gap(theme::CONTROL_GAP)
                    .child(Icon::new(IconName::Search).size(px(15.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&p.search).appearance(false)),
                    )
                    .when(!q.is_empty(), |d| {
                        d.child(
                            Button::new("clear-query")
                                .ghost()
                                .compact()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if let Some(p) = &s.picker {
                                        p.search.update(cx, |i, cx| {
                                            i.set_value("", w, cx);
                                            i.focus(w, cx)
                                        });
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new("refresh-models")
                            .ghost()
                            .compact()
                            .icon(IconName::RefreshCw)
                            .tooltip("Refresh providers")
                            .on_click(cx.listener(|s, _, _, cx| s.refresh_health(cx))),
                    )
                    .child(
                        Button::new("escape-picker")
                            .ghost()
                            .compact()
                            .label("Esc")
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss_picker(w, cx))),
                    ),
            )
            .child(list)
            .when_some(p.info.as_ref(), |d, choice| {
                d.child(self.details(choice, cx))
            })
            .when(p.tab == 1 && q.is_empty(), |d| {
                d.child(self.clear_history(cx))
            })
            .when(p.tab >= 2, |d| {
                d.child(
                    Button::new("custom-model")
                        .ghost()
                        .compact()
                        .disabled(!valid)
                        .label(if valid {
                            format!("Use custom {} ID", provider(kind))
                        } else if kind == OpenCode {
                            "Type provider/model above for a custom ID".into()
                        } else {
                            "Type a custom model ID above".into()
                        })
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.choose((kind, custom.clone()), w, cx)),
                        ),
                )
            })
            .child(
                h_flex()
                    .border_t_1()
                    .border_color(c.border)
                    .p(theme::INSET)
                    .gap(theme::CONTROL_GAP)
                    .text_size(theme::scaled(11.))
                    .text_color(c.muted_foreground)
                    .child(div().flex_1().min_w_0().truncate().child(status))
                    .child(theme::keycap("↑↓", cx))
                    .child("Move")
                    .child(theme::keycap("↵", cx))
                    .child("Select"),
            );
        h_flex()
            .id("picker-surface")
            .occlude()
            .w(px(520.))
            .h(px(456.))
            .bg(c.muted)
            .rounded(theme::SURFACE_RADIUS)
            .overflow_hidden()
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.picker = None;
                cx.notify();
            }))
            .capture_action(
                cx.listener(|s, _: &gpui_kit::component::input::Escape, w, cx| {
                    s.dismiss_picker(w, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(cx.listener(|s, _: &CancelPanel, w, cx| {
                s.dismiss_picker(w, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                let Some(p) = &mut s.picker else { return };
                match e.keystroke.key.as_str() {
                    "up" | "down" if !targets.is_empty() => {
                        p.cursor = if e.keystroke.key == "up" {
                            p.cursor.saturating_sub(1)
                        } else {
                            p.cursor + 1
                        }
                        .min(targets.len() - 1);
                        p.scroll.scroll_to_item(targets[p.cursor].0);
                        cx.notify();
                    }
                    "left" | "right" if q.is_empty() && !locked => {
                        p.tab = if e.keystroke.key == "left" { 2 } else { 3 };
                        p.reset();
                        if let Some(mut p) = s.picker.take() {
                            s.focus_preferred(&mut p);
                            s.picker = Some(p);
                        }
                        cx.notify();
                    }
                    "enter" => {
                        if let Some((_, choice)) = targets.get(p.cursor) {
                            s.choose(choice.clone(), w, cx)
                        } else if valid && p.tab >= 2 && targets.is_empty() {
                            s.choose((kind, q.clone()), w, cx)
                        }
                    }
                    "escape" => s.dismiss_picker(w, cx),
                    _ => return,
                }
                cx.stop_propagation();
                w.prevent_default();
            }))
            .child(rail)
            .child(right)
    }
    fn model_row(
        &self,
        p: &Picker,
        i: usize,
        row: &Row,
        focus: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let c = &cx.theme().colors;
        let choice = &row.choice;
        let t = self.nav.thread_at(p.key);
        let selected = t.provider == choice.0 && t.model == choice.1;
        let fav = self.nav.prefs.favorites.contains(choice);
        let m = self.model(choice);
        let id = choice.clone();
        let star = choice.clone();
        let detail = choice.clone();
        let sub = if p.tab == 1 {
            let elapsed = self
                .nav
                .prefs
                .recent
                .iter()
                .find(|(k, s, _)| (*k, s) == (id.0, &id.1))
                .and_then(|r| r.2.elapsed().ok())
                .map_or(0, |d| d.as_secs() / 60);
            format!("{} · {elapsed}m ago", provider(id.0))
        } else {
            format!("{} · {}", provider(id.0), id.1)
        };
        h_flex()
            .id(("model", i))
            .h(px(42.))
            .flex_shrink_0()
            .gap(theme::CONTROL_GAP)
            .px(theme::ROW_INSET)
            .rounded(theme::CONTROL_RADIUS)
            .border_1()
            .border_color(if focus {
                c.primary
            } else {
                transparent_black()
            })
            .when(selected, |d| d.bg(c.primary.opacity(0.14)))
            .when(focus && !selected, |d| d.bg(theme::row_selected(cx)))
            .when(!selected && !focus, |d| {
                d.hover(|d| d.bg(theme::row_hover(cx)))
            })
            .child(
                v_flex()
                    .id(("pick", i))
                    .min_w_0()
                    .flex_1()
                    .px(px(4.))
                    .when(!row.disabled, |d| {
                        d.on_click(cx.listener(move |s, _, w, cx| s.choose(id.clone(), w, cx)))
                    })
                    .when(row.disabled, |d| d.text_color(c.muted_foreground))
                    .child(div().truncate().child(self.name(choice)))
                    .when(p.tab < 2 || !p.search.read(cx).value().is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(theme::scaled(11.))
                                .text_color(c.muted_foreground)
                                .child(sub),
                        )
                    }),
            )
            .when(row.disabled, |d| {
                d.child(theme::badge(
                    if m.is_some_and(|m| m.disabled) {
                        "Unavailable"
                    } else {
                        "Locked"
                    },
                    c.warning,
                    c.warning,
                ))
            })
            .when(
                !choice.1.is_empty()
                    && (m.is_some_and(|m| m.default)
                        || choice.1
                            == if choice.0 == Codex {
                                &self.nav.prefs.codex_model
                            } else {
                                &self.nav.opencode_model
                            }
                            .as_str()),
                |d| d.child(theme::badge("Default", c.primary, c.primary)),
            )
            .when(
                !self.nav.prefs.hide_free && m.is_some_and(|m| m.free),
                |d| d.child(theme::badge("FREE", c.success, c.success)),
            )
            .when_some(
                m.and_then(|m| m.context)
                    .filter(|_| !self.nav.prefs.hide_context),
                |d, n| {
                    d.child(
                        div()
                            .text_size(theme::scaled(11.))
                            .text_color(c.muted_foreground)
                            .child(format!("{}k", n / 1000)),
                    )
                },
            )
            .when(!choice.1.is_empty(), |d| {
                d.child(
                    Button::new(("details", i))
                        .compact()
                        .ghost()
                        .icon(IconName::Info)
                        .tooltip(choice.1.clone())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.picker {
                                p.info = (p.info.as_ref() != Some(&detail)).then(|| detail.clone());
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new(("star", i))
                        .compact()
                        .ghost()
                        .tooltip(if fav {
                            "Remove favorite"
                        } else {
                            "Add favorite"
                        })
                        .child(
                            div()
                                .text_color(if fav { c.warning } else { c.muted_foreground })
                                .child(if fav { "★" } else { "☆" }),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let f = &mut s.nav.prefs.favorites;
                            if f.contains(&star) {
                                f.retain(|v| v != &star);
                            } else {
                                f.push(star.clone());
                            }
                            if let Some(p) = &mut s.picker {
                                p.cursor = 0;
                            }
                            s.save_session();
                            cx.notify();
                        })),
                )
            })
            .child(div().w(px(16.)).text_color(c.primary).when(selected, |d| {
                d.child(Icon::new(IconName::Check).size(px(14.)))
            }))
    }
    fn details(&self, choice: &Choice, cx: &Context<Self>) -> Div {
        let m = self.model(choice);
        let id = choice.1.clone();
        let choice = choice.clone();
        v_flex()
            .bg(cx.theme().sidebar)
            .border_t_1()
            .border_color(cx.theme().border)
            .p(theme::INSET)
            .gap(theme::CONTROL_GAP)
            .text_size(theme::scaled(12.))
            .child(div().truncate().child(id.clone()))
            .when_some(m, |d, m| {
                d.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(m.details.clone()),
                )
                .when(!m.efforts.is_empty(), |d| {
                    d.child(div().truncate().child(m.efforts.join(" · ")))
                })
            })
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        Button::new("copy-model")
                            .compact()
                            .label("Copy ID")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                            }),
                    )
                    .child(
                        Button::new("default-model")
                            .compact()
                            .disabled(m.is_some_and(|m| m.disabled))
                            .label("Set as default")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if choice.0 == Codex {
                                    s.nav.prefs.codex_model.clone_from(&choice.1);
                                    s.nav.prefs.codex_effort = None;
                                } else {
                                    s.nav.opencode_model.clone_from(&choice.1);
                                }
                                if let Some(p) = &mut s.picker {
                                    p.info = None;
                                }
                                s.save_session();
                                cx.notify();
                            })),
                    ),
            )
    }
    fn clear_history(&self, cx: &Context<Self>) -> Button {
        Button::new("clear-model-history")
            .compact()
            .ghost()
            .label("Clear recent models")
            .on_click(cx.listener(|s, _, _, cx| {
                s.nav.prefs.recent.clear();
                s.save_session();
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Codex, OpenCode, allowed, matches_query};
    #[test]
    fn search_matches_discontinuous_letters_and_ignores_case() {
        assert!(matches_query("OpenCode opencode/big-pickle", "BIG pkl"));
        assert!(matches_query("Codex GPT-5.4", "gpt54"));
        assert!(!matches_query("Codex GPT-5.4", "pickle"));
    }
    #[test]
    fn locked_threads_can_only_change_models_within_the_same_provider() {
        assert!(allowed(false, Codex, OpenCode));
        assert!(allowed(true, Codex, Codex));
        assert!(!allowed(true, Codex, OpenCode));
        assert!(!allowed(true, OpenCode, Codex));
    }
}
