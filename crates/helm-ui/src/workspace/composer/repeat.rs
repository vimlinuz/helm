use super::*;
use gpui_kit::component::dialog::DialogButtonProps;

pub(super) fn latest_prompt(entries: &[Entry]) -> Option<&str> {
    entries.iter().rev().find_map(|entry| match entry {
        Entry::User { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

impl Workspace {
    pub(in crate::workspace) fn repeatable(&self, key: ThreadKey) -> Option<&str> {
        let view = self.transcripts.get(&key)?;
        let t = self.nav.thread_at(key);
        if view.example.is_some()
            || view.composer.checking
            || view.composer.draft.editing.is_some()
            || t.removed
            || t.archived
            || !t.queue.is_empty()
            || !matches!(self.activity(key), Activity::Completed | Activity::Failed)
        {
            return None;
        }
        latest_prompt(&t.entries)
            .filter(|text| !text.trim().is_empty() && !text.contains("[Image: "))
    }

    pub(in crate::workspace) fn confirm_repeat(
        &mut self,
        key: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = self.repeatable(key) else {
            return;
        };
        let t = self.nav.thread_at(key);
        let item = QueuedPrompt {
            text: text.to_owned(),
            files: vec![],
            model: t.model.clone(),
            effort: t.effort.clone(),
            permissions: t.permissions,
        };
        self.confirm_resend(key, item, false, w, cx);
    }

    pub(super) fn confirm_resend(
        &mut self,
        key: ThreadKey,
        item: QueuedPrompt,
        from_draft: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.nav.thread_at(key).entries.len();
        let activity = self.activity(key);
        let owner = cx.weak_entity();
        let (label, title) = if activity == Activity::Failed {
            ("Retry", "Retry failed request?")
        } else {
            ("Regenerate", "Regenerate response?")
        };
        w.open_alert_dialog(cx, move |d, _, _| {
            let owner = owner.clone();
            let item = item.clone();
            d.centered().confirm().title(title)
                .description(v_flex().gap(px(10.))
                    .child("Send this prompt again with the current settings? This adds a turn and may repeat commands, change files or incur charges.")
                    .child(div().id("repeat-text").max_h(px(144.)).overflow_y_scroll().child(item.text.clone())))
                .button_props(DialogButtonProps::default().ok_text(label))
                .on_ok(move |_, w, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.nav.selected_thread().map(|(k, _)| k) != Some(key)
                            || this.nav.thread_at(key).permissions != item.permissions
                            || this.nav.thread_at(key).entries.len() != count
                            || this.activity(key) != activity || this.project_busy(key)
                            || (!from_draft && this.repeatable(key) != Some(item.text.as_str())) {
                            w.push_notification("Conversation changed or project busy. Review before sending.", cx);
                            return;
                        }
                        if from_draft {
                            this.prepare_prompt(key, item.clone(), false, w, cx);
                        } else {
                            this.dispatch_prompt(key, item.clone(), w, cx);
                        }
                    });
                    true
                })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, latest_prompt};
    #[test]
    fn repeat_uses_the_last_user_turn_even_after_tools_and_errors() {
        let user = |text: &str| Entry::User {
            tokens: None,
            detail: String::new(),
            text: text.into(),
        };
        assert_eq!(latest_prompt(&[]), None);
        assert_eq!(
            latest_prompt(&[
                user("first"),
                user("last"),
                Entry::Tool {
                    summary: String::new(),
                    detail: String::new(),
                    output: String::new(),
                    exit_code: None,
                    failed: false
                },
                Entry::Assistant {
                    detail: String::new(),
                    markdown: "reply".into()
                }
            ]),
            Some("last")
        );
    }
}
