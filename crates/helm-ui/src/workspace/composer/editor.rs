use super::*;
use gpui_kit::component::input::{Escape, IndentInline, InlineToken, Input, MoveDown, MoveUp};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Overlay {
    History,
    Context,
    Usage,
}
const COMMANDS: &[(&str, &str)] = &[
    ("review", "Review current Git changes"),
    ("explain", "Explain selected code"),
    ("fix", "Investigate and fix an issue"),
    ("plan", "Create an implementation plan"),
    ("test", "Run or generate tests"),
    ("commit", "Prepare a Git commit"),
    ("diff", "Show Git changes"),
    ("summarize", "Summarize this conversation"),
    ("model", "Choose a model"),
    ("history", "Restore a previous prompt"),
    ("context", "Manage context"),
    ("settings", "Open settings"),
    ("new", "Start a new thread"),
    ("clear", "Clear the current draft"),
];

fn trigger(text: &str, end: usize) -> Option<(usize, char, &str)> {
    let prefix = text.get(..end)?;
    let start = prefix
        .rfind(char::is_whitespace)
        .map_or(0, |i| i + prefix[i..].chars().next().unwrap().len_utf8());
    let token = &prefix[start..];
    let marker = token.chars().next()?;
    if marker == '@' || (start == 0 && marker == '/' && end == text.len()) {
        Some((start, marker, &token[1..]))
    } else {
        None
    }
}
fn fuzzy(text: &str, q: &str) -> bool {
    let mut chars = text.chars().flat_map(char::to_lowercase);
    q.chars()
        .flat_map(char::to_lowercase)
        .all(|c| chars.any(|v| v == c))
}
#[derive(Clone)]
enum OptionItem {
    File(usize, usize, String),
    Command(&'static str, &'static str),
    History(String),
}
impl OptionItem {
    fn label(&self) -> String {
        match self {
            Self::File(_, _, name) => name.clone(),
            Self::Command(name, desc) => format!("/{name}     {desc}"),
            Self::History(text) => text.lines().next().unwrap_or_default().into(),
        }
    }
}
impl Workspace {
    pub(super) fn insert_prompt(
        &mut self,
        key: ThreadKey,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = &mut self.transcripts.get_mut(&key).unwrap().composer.draft;
        draft.overlay = None;
        draft.dismissed = false;
        draft.input.update(cx, |i, cx| {
            i.insert(text.to_owned(), w, cx);
            i.focus(w, cx);
        });
        self.nav.thread_mut(key).draft = draft.input.read(cx).value().to_string();
        self.save_session();
        cx.notify();
    }
    pub(super) fn clear_input(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let d = &mut self.transcripts.get_mut(&key).unwrap().composer.draft;
        d.overlay = None;
        d.preview = None;
        d.editing = None;

        d.error = None;
        d.input.update(cx, |i, cx| {
            i.set_value("", w, cx);
            i.focus(w, cx);
        });
        if d.expanded {
            self.expand_editor(key, w, cx);
        }
        cx.notify();
    }
    fn expand_editor(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let d = &mut self.transcripts.get_mut(&key).unwrap().composer.draft;
        d.expanded = !d.expanded;
        d.input.update(cx, |i, cx| {
            i.set_submit_on_enter(!d.expanded, cx);
            i.focus(w, cx);
        });
        cx.notify();
    }
    fn options(&self, key: ThreadKey, cx: &App) -> Option<(&'static str, Vec<OptionItem>)> {
        let view = &self.transcripts[&key];
        let d = &view.composer.draft;
        if view.example.is_some() || d.dismissed || self.picker.is_some() {
            return None;
        }
        let input = d.input.read(cx);
        let value = input.value();
        if d.overlay == Some(Overlay::History) {
            let query = d.history.read(cx).value();
            let t = self.nav.thread_at(key);
            return Some((
                "Prompt history",
                t.entries
                    .iter()
                    .skip(t.history_start)
                    .rev()
                    .filter_map(|e| match e {
                        Entry::User { text, .. } if fuzzy(text, &query) => {
                            Some(OptionItem::History(text.clone()))
                        }
                        _ => None,
                    })
                    .take(50)
                    .collect(),
            ));
        }
        if d.overlay.is_some() {
            return None;
        }
        let end = input.cursor();
        let (start, ch, q) = trigger(&value, end)?;
        if ch == '/' {
            return Some((
                "Commands",
                COMMANDS
                    .iter()
                    .filter(|(name, _)| fuzzy(name, q))
                    .map(|(a, b)| OptionItem::Command(a, b))
                    .collect(),
            ));
        }
        let mut files = std::collections::BTreeSet::new();
        if let Some((repo, _)) = self.git_panel.as_ref().and_then(|r| r.read(cx).context()) {
            for path in &repo.files {
                for part in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
                    let Some(name) = part.to_str() else { continue };
                    if fuzzy(name, q) {
                        let suffix = if part == path { "" } else { "/" };
                        files.insert(format!("{name}{suffix}"));
                    }
                }
                if files.len() >= 150 {
                    break;
                }
            }
        }
        let mut files: Vec<_> = files.into_iter().collect();
        files.sort_by_key(|name| (!name.to_lowercase().contains(&q.to_lowercase()), name.len()));
        Some((
            "Files and folders",
            files
                .into_iter()
                .take(60)
                .map(|s| OptionItem::File(start, end, s))
                .collect(),
        ))
    }
    pub(super) fn apply_suggestion(
        &mut self,
        key: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, items)) = self.options(key, cx) else {
            return false;
        };
        let cursor = self.transcripts[&key].composer.draft.cursor;
        if let Some(option) = items.into_iter().nth(cursor) {
            self.accept_option(key, option, w, cx);
        }
        true
    }
    fn accept_option(
        &mut self,
        key: ThreadKey,
        option: OptionItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let d = &mut self.transcripts.get_mut(&key).unwrap().composer.draft;
        d.overlay = None;
        d.dismissed = true;
        d.cursor = 0;
        let input = d.input.clone();
        match option {
            OptionItem::File(start, end, name) => {
                input.update(cx, |i, cx| {
                    let token =
                        InlineToken::new(name.clone(), format!("@\"{name}\"")).with_label(name);
                    if i.replace_range_with_token(start..end, token, w, cx).is_ok() {
                        i.insert(" ", w, cx);
                    }
                    i.focus(w, cx);
                });
            }
            OptionItem::History(text) => {
                input.update(cx, |i, cx| {
                    i.set_value("", w, cx);
                    i.insert(text, w, cx);
                    i.focus(w, cx);
                });
            }
            OptionItem::Command(name, desc) => {
                input.update(cx, |i, cx| i.set_value("", w, cx));
                d.dismissed = false;
                match name {
                    "model" => self.toggle_picker(w, cx),
                    "new" => self.new_thread(w, cx),
                    "settings" => self.show(Panel::Settings, w, cx),
                    "history" => self.add_context(key, ContextAction::History, w, cx),
                    "context" => d.overlay = Some(Overlay::Context),
                    "diff" => self.review = true,
                    "clear" => {
                        self.nav.thread_mut(key).attachments.clear();
                        self.clear_input(key, w, cx);
                    }
                    _ => self.insert_prompt(key, &format!("{desc}. "), w, cx),
                }
            }
        }
        self.nav.thread_mut(key).draft = input.read(cx).value().to_string();
        self.save_session();
        cx.notify();
    }
    fn close_editor_layer(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let has_options = self.options(key, cx).is_some();
        let d = &mut self.transcripts.get_mut(&key).unwrap().composer.draft;
        if d.preview.take().is_none() && d.overlay.take().is_none() && !has_options && d.expanded {
            self.expand_editor(key, w, cx);
        } else {
            d.dismissed = true;
            d.input.update(cx, |i, cx| i.focus(w, cx));
        }
        cx.notify();
    }
    pub(super) fn prompt_editor(&self, key: ThreadKey, cx: &Context<Self>) -> impl IntoElement {
        let d = &self.transcripts[&key].composer.draft;
        let expanded = d.expanded;
        let c = &cx.theme().colors;
        let owner = cx.weak_entity();
        let options = self.options(key, cx);
        let mut content = v_flex().relative().flex_1().min_w_0();
        if let Some((title, items)) = &options {
            let mut popup = v_flex()
                .id("suggestions")
                .w(px(360.))
                .p(px(6.))
                .gap(px(3.))
                .bg(c.sidebar)
                .border_1()
                .border_color(c.border)
                .rounded(theme::SURFACE_RADIUS)
                .shadow_lg()
                .occlude()
                .on_mouse_down_out(cx.listener(move |s, _, _, cx| {
                    let d = &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                    d.overlay = None;
                    d.dismissed = true;
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .justify_between()
                        .px(px(6.))
                        .py(px(4.))
                        .text_size(theme::scaled(12.))
                        .text_color(c.muted_foreground)
                        .child(format!("{title} · {}", items.len()))
                        .when(d.overlay == Some(Overlay::History), |r| {
                            r.child(
                                Button::new("clear-history")
                                    .ghost()
                                    .compact()
                                    .label("Clear history")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let t = s.nav.thread_mut(key);
                                        t.history_start = t.entries.len();
                                        s.save_session();
                                        cx.notify();
                                    })),
                            )
                        }),
                );
            if d.overlay == Some(Overlay::History) {
                popup = popup.child(Input::new(&d.history).cleanable(true));
            }
            if items.is_empty() {
                popup = popup.child(div().p(px(12.)).child("No matches"));
            }
            let start = d.cursor.saturating_sub(6);
            for (i, option) in items.iter().enumerate().skip(start).take(7) {
                let option = option.clone();
                popup = popup.child(
                    h_flex()
                        .id(("suggestion", i))
                        .h(px(32.))
                        .gap(px(7.))
                        .px(px(7.))
                        .rounded(theme::CONTROL_RADIUS)
                        .cursor_pointer()
                        .when(i == d.cursor, |r| r.bg(c.primary.opacity(0.16)))
                        .hover(|r| r.bg(c.accent))
                        .child(
                            Icon::new(match &option {
                                OptionItem::File(_, _, n) if n.ends_with('/') => Glyph::Folder,
                                OptionItem::File(..) => Glyph::File,
                                OptionItem::History(_) => Glyph::Clock,
                                _ => Glyph::SquareTerminal,
                            })
                            .size(px(14.)),
                        )
                        .child(div().truncate().child(option.label()))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.accept_option(key, option.clone(), w, cx)
                        })),
                );
            }
            popup = popup.child(
                div()
                    .px(px(7.))
                    .text_size(theme::scaled(11.))
                    .text_color(c.muted_foreground)
                    .child("↑↓ Navigate     Enter Select     Esc Close"),
            );
            content = content.child(
                deferred(
                    anchored()
                        .anchor(if expanded {
                            Anchor::TopLeft
                        } else {
                            Anchor::BottomLeft
                        })
                        .offset(point(px(0.), px(if expanded { 56. } else { -5. })))
                        .snap_to_window_with_margin(px(8.))
                        .child(popup),
                )
                .with_priority(2),
            );
        }
        let textarea = Textarea::new(&d.input)
            .appearance(false)
            .bordered(false)
            .when(expanded, |i| i.h(relative(1.)))
            .on_paste(move |item, w, cx| {
                if item
                    .entries()
                    .iter()
                    .all(|entry| matches!(entry, ClipboardEntry::String(_)))
                {
                    return false;
                }
                let owner = owner.clone();
                let item = item.clone();
                w.defer(cx, move |w, cx| {
                    let _ = owner.update(cx, |s, cx| s.paste_context(key, item, w, cx));
                });
                true
            });
        let enabled = options.is_some() || expanded || d.overlay.is_some() || d.preview.is_some();
        h_flex()
            .items_start()
            .when(expanded, |r| r.flex_1().min_h_0())
            .when(enabled, |r| {
                r.capture_action(cx.listener(move |s, _: &Escape, w, cx| {
                    s.close_editor_layer(key, w, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(move |s, _: &CancelPanel, w, cx| {
                    s.close_editor_layer(key, w, cx);
                    cx.stop_propagation();
                }))
            })
            .when(
                options.is_some()
                    || (!expanded
                        && d.input.read(cx).value().is_empty()
                        && d.overlay.is_none()
                        && self.transcripts[&key].example.is_none()),
                |r| {
                    r.capture_action(cx.listener(move |s, _: &MoveUp, w, cx| {
                        if s.options(key, cx).is_some() {
                            let d = &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                            d.cursor = d.cursor.saturating_sub(1);
                            cx.notify();
                        } else {
                            s.add_context(key, ContextAction::History, w, cx);
                        }
                        cx.stop_propagation();
                    }))
                },
            )
            .when(options.is_some(), |r| {
                r.capture_action(cx.listener(move |s, _: &MoveDown, _, cx| {
                    if let Some((_, items)) = s.options(key, cx) {
                        let d = &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                        d.cursor = (d.cursor + 1).min(items.len().saturating_sub(1));
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(move |s, _: &IndentInline, w, cx| {
                    s.apply_suggestion(key, w, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(
                    move |s, a: &gpui_kit::component::input::Enter, w, cx| {
                        if !a.shift && s.apply_suggestion(key, w, cx) {
                            cx.stop_propagation();
                        }
                    },
                ))
            })
            .child(content.child(textarea))
            .child(
                Button::new("expand-editor")
                    .compact()
                    .ghost()
                    .icon(if expanded {
                        Glyph::Minimize
                    } else {
                        Glyph::Maximize
                    })
                    .tooltip(if expanded {
                        "Collapse editor"
                    } else {
                        "Expand editor"
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.expand_editor(key, w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{fuzzy, trigger};
    #[test]
    fn triggers_respect_utf8_and_token_boundaries() {
        let text = "修正 @src";
        assert_eq!(trigger(text, text.len()), Some((7, '@', "src")));
        assert_eq!(trigger("foo@bar", 7), None);
        assert_eq!(trigger("/rev", 4), Some((0, '/', "rev")));
        assert_eq!(trigger("see /tmp", 8), None);
        assert_eq!(trigger(text, 1), None);
        assert!(fuzzy("src/Auth/login.rs", "athlg"));
    }
}
