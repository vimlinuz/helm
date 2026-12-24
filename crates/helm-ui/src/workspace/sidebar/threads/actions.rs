use super::*;
#[derive(Clone, Copy)]
pub(super) enum Command {
    Window,
    Pin(bool),
    Rename,
    Fork,
    Duplicate,
    Move(usize),
    NewWorkspace,
    Copy(&'static str),
    Export(&'static str),
    Terminal,
    Files,
    Changes,
    Unread(bool),
    Archive(bool),
    Delete,
    Latest,
    Agents,
    Stop,
    Restore,
    Fresh,
}

use gpui_kit::component::text::TextView;
use helm_core::Entry;

impl Workspace {
    pub(super) fn available(&self, keys: &[ThreadKey]) -> bool {
        keys.iter()
            .all(|&k| !self.nav.thread_at(k).removed && !self.busy_thread(k))
    }
    pub(super) fn run_thread_action(
        &mut self,
        keys: &[ThreadKey],
        cmd: Command,
        w: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        use Command::*;
        let Some(&k) = keys.first() else { return };
        if k.0 != self.nav.active || keys.iter().any(|&key| self.nav.thread_at(key).removed) {
            return;
        }
        if matches!(
            cmd,
            Archive(_) | Move(_) | NewWorkspace | Delete | Fork | Duplicate | Restore | Fresh
        ) && !self.available(keys)
        {
            return;
        }
        let path = self.nav.spaces[k.0].projects[k.1].path.clone();
        let t = self.nav.thread_at(k);
        match cmd {
            Rename => return self.rename_thread(k, w, cx),
            Stop => return self.stop_agent(k, cx),
            Agents => return self.show(Panel::Agents, w, cx),
            Latest | Fresh | Restore | Changes | Terminal => {
                self.select_thread(k.1, k.2, w, cx);
                match cmd {
                    Fresh => self.fresh_thread(k, cx),
                    Restore => self.restore_thread(k, w, cx),
                    Latest => {
                        if let Some(v) = self.transcripts.get(&k) {
                            v.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
                        }
                    }
                    Changes => {
                        self.review = true;
                        self.git_panel = None;
                    }
                    Terminal => {
                        self.terminal_open = false;
                        self.toggle_terminal(&ToggleTerminal, w, cx);
                    }
                    _ => {}
                }
            }
            Window => {
                let title = t.title.clone();
                let text = conversation(t, true);
                gpui_kit::open_window(WindowOptions::default(), cx, move |w, cx| {
                    w.set_window_title(&format!("Helm · {title} · Read only"));
                    cx.new(|_| TranscriptWindow(text))
                })
                .detach_and_log_err(cx);
            }
            Files => {
                let task = cx.background_executor().spawn(async move {
                    std::process::Command::new("xdg-open").arg(path).status()
                });
                cx.spawn_in(w, async move |_, cx| {
                    if !task.await.is_ok_and(|s| s.success()) {
                        let _ = cx.update(|w, cx| {
                            w.push_notification("Could not open the project folder", cx)
                        });
                    }
                })
                .detach();
            }
            Copy(what) => {
                let value = match what {
                    "title" => t.title.clone(),
                    "id" => {
                        // Persist IDs assigned while loading pre-ID sessions.
                        self.save_session();
                        t.id.clone()
                    }
                    "session" => t.session_id.clone().unwrap_or_default(),
                    "path" => path.display().to_string(),
                    _ => conversation(t, true),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(value));
            }
            Export(ext) => self.export_threads(keys, ext, path, w, cx),
            Delete => self.confirm_delete(keys.to_vec(), w, cx),
            Fork => self.fork_dialog(k, None, w, cx),
            Duplicate => {
                let mut copy = t.fork(format!("{} (copy)", t.title), t.entries.len());
                copy.draft.clone_from(&t.draft);
                copy.attachments.clone_from(&t.attachments);
                self.insert_thread(k.0, path, copy, w, cx);
            }
            NewWorkspace => self.new_space_dialog(keys.to_vec(), w, cx),
            Move(index) => self.move_threads(keys, index, w, cx),
            Pin(_) | Unread(_) | Archive(_) => {
                for &key in keys {
                    match cmd {
                        Pin(v) => self.nav.thread_mut(key).pinned = v,
                        Unread(v) => self.nav.thread_mut(key).unread = v,
                        Archive(v) => self.nav.spaces[key.0].projects[key.1].archive(key.2, v),
                        _ => unreachable!(),
                    }
                }
                self.nav.selection.clear();
                self.save_session();
            }
        }
        cx.notify();
    }
    pub(super) fn insert_thread(
        &mut self,
        space: usize,
        path: PathBuf,
        thread: Thread,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav.active = space;
        let ws = self.nav.current_mut();
        let p = ws.open_project(path);
        let project = &mut ws.projects[p];
        let t = project.threads.len();
        project.threads.push(thread);
        self.select_thread(p, t, w, cx);
    }
    pub(super) fn move_threads(
        &mut self,
        keys: &[ThreadKey],
        target: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.available(keys) || target == keys[0].0 {
            return;
        }
        for &k in keys {
            let source = &mut self.nav.spaces[k.0].projects[k.1];
            let path = source.path.clone();
            let thread = source.threads[k.2].clone();
            source.remove(k.2);
            self.transcripts.remove(&k);
            let dest = &mut self.nav.spaces[target];
            let p = dest.open_project(path);
            let project = &mut dest.projects[p];
            if !thread.archived {
                project.active_thread = Some(project.threads.len());
            }
            project.threads.push(thread);
        }
        self.nav.selection.clear();
        self.save_session();
        w.push_notification(format!("Moved to {}", self.nav.spaces[target].name), cx);
        cx.notify();
    }
    fn export_threads(
        &self,
        keys: &[ThreadKey],
        ext: &'static str,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let threads: Vec<_> = keys
            .iter()
            .map(|&k| self.nav.thread_at(k).clone())
            .collect();
        let picker = cx.prompt_for_new_path(&path, Some(&format!("threads.{ext}")));
        cx.spawn_in(w, async move |_, cx| {
            let path = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                _ => {
                    let _ = cx
                        .update(|w, cx| w.push_notification("Unable to open the save dialog", cx));
                    return;
                }
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let data = export_data(&threads, ext)?;
                    use std::io::Write;
                    std::fs::File::create_new(path)?.write_all(data.as_bytes())
                })
                .await;
            let _ = cx.update(|w, cx| {
                w.push_notification(
                    match result {
                        Ok(()) => "Exported conversations".into(),
                        Err(e) => format!("Export failed: {e}"),
                    },
                    cx,
                )
            });
        })
        .detach();
    }
}
fn export_data(threads: &[Thread], ext: &str) -> std::io::Result<String> {
    if ext == "json" {
        let records = threads
            .iter()
            .map(|t| serde_json::json!({"title":t.title,"provider":t.provider,"entries":t.entries}))
            .collect::<Vec<_>>();
        Ok(serde_json::to_string_pretty(&records)?)
    } else {
        Ok(threads
            .iter()
            .map(|t| conversation(t, ext == "md"))
            .collect::<Vec<_>>()
            .join("\n\n"))
    }
}

fn conversation(t: &Thread, markdown: bool) -> String {
    use std::fmt::Write;
    let mut result = format!("{}{}\n", if markdown { "# " } else { "" }, t.title);
    for e in &t.entries {
        let (label, text) = match e {
            Entry::User { text, .. } => ("Developer", text),
            Entry::Summary(text) => ("Reasoning summary", text),
            Entry::Assistant { markdown, .. } => ("Assistant", markdown),
            Entry::Tool {
                summary, output, ..
            } => (summary.as_str(), output),
        };
        let prefix = if markdown { "## " } else { "" };
        let _ = writeln!(result, "\n{prefix}{label}\n");
        if markdown && matches!(e, Entry::Tool { .. }) {
            // Keep arbitrary output inert even when the tool prints Markdown fences.
            for line in text.split('\n') {
                let _ = writeln!(result, "    {line}");
            }
        } else {
            let _ = writeln!(result, "{text}");
        }
    }
    result
}
struct TranscriptWindow(String);
impl Render for TranscriptWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("transcript")
            .size_full()
            .overflow_y_scroll()
            .p(px(24.))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                TextView::markdown("detached", self.0.clone())
                    .selectable(true)
                    .scrollable(false),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Model, export_data};
    #[test]
    fn exports_include_conversations_without_private_session_state() {
        let mut workspace = Model::new("Local".into());
        let p = workspace.open_project("/test".into());
        workspace.create_thread(p, "Review");
        let threads = &mut workspace.projects[p].threads;
        threads[0].session_id = Some("hidden-id".into());
        threads[0].draft = "unsent".into();
        threads[0].entries.push(Entry::Tool {
            summary: "Read".into(),
            detail: String::new(),
            output: "output\n~~~\n# test".into(),
            failed: false,
            exit_code: Some(0),
        });
        for format in ["md", "txt", "json"] {
            let data = export_data(threads, format).unwrap();
            assert!(data.contains("Review") && data.contains("output"));
            assert!(!data.contains("hidden-id") && !data.contains("unsent"));
            if format == "md" {
                assert!(data.contains("    # test"));
            }
        }
    }
}
