use super::*;
use editor::Overlay;
use gpui_kit::component::dialog::DialogButtonProps;

pub(super) fn permission_label(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask => "Ask when needed",
        PermissionMode::ReadOnly => "Read only",
        PermissionMode::Auto => "Auto approve",
        PermissionMode::FullAccess => "Full access",
        PermissionMode::OpenCodeApproveAll => "Approve all",
    }
}

use std::{io::Write, path::Path};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ContextAction {
    Files,
    Images,
    Folders,
    Clipboard,
    Mention,
    Changes,
    Diff,
    Branch,
    TerminalOutput,
    Manage,
    History,
    Usage,
}
const MAX_IMAGES: u64 = 16 * 1024 * 1024;
pub(super) fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif"
        )
    })
}

fn check_files(paths: &[PathBuf], vision: Option<bool>) -> Option<String> {
    let mut bytes = 0;
    for path in paths {
        let Ok(meta) = path.metadata() else {
            return Some(format!("Missing attachment · {}", path.display()));
        };
        if is_image(path) {
            if !meta.is_file() || meta.len() > MAX_IMAGES - bytes {
                return Some("Images must be regular files totaling at most 16 MiB.".into());
            }
            bytes += meta.len();
            if vision == Some(false) {
                return Some(
                    "This model does not accept images. Choose another model or remove the image."
                        .into(),
                );
            }
        }
    }
    None
}
impl Workspace {
    pub(super) fn prepare_prompt(
        &mut self,
        key: ThreadKey,
        item: QueuedPrompt,
        queued: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.nav.thread_at(key);
        let model = self.health[usize::from(t.provider == ProviderKind::OpenCode)]
            .iter()
            .flat_map(|h| &h.models)
            .find(|m| {
                if item.model.is_empty() {
                    m.default
                } else {
                    m.id == item.model
                }
            });
        if item.files.is_empty() {
            self.finish_checks(key, item, queued, None, w, cx);
            return;
        }
        let vision = model.and_then(|m| m.vision);
        self.transcripts.get_mut(&key).unwrap().composer.checking = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let error = check_files(&item.files, vision);
            (item, error)
        });
        cx.spawn_in(w, async move |s, cx| {
            let (item, error) = task.await;
            let _ = s.update_in(cx, |s, w, cx| {
                s.finish_checks(key, item, queued, error, w, cx)
            });
        })
        .detach();
    }
    fn finish_checks(
        &mut self,
        key: ThreadKey,
        item: QueuedPrompt,
        queued: bool,
        error: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        let state = &mut view.composer;
        state.checking = false;
        cx.notify();
        let t = self.nav.thread_at(key);
        if t.removed || view.example.is_some() {
            return;
        }
        if queued {
            if state.paused
                || t.archived
                || t.queue.first() != Some(&item)
                || state.draft.editing.is_some()
            {
                state.paused = true;
                return;
            }
        } else if state.draft.input.read(cx).value() != item.text
            || t.attachments != item.files
            || t.model != item.model
            || t.effort != item.effort
            || t.permissions != item.permissions
            || self.nav.selected_thread().is_none_or(|(k, _)| k != key)
        {
            state.draft.error =
                Some("Draft changed during validation. Review it and send again.".into());
            return;
        }
        if let Some(e) = error {
            if queued {
                state.paused = true;
            }
            state.draft.error = Some(e);
            return;
        }
        if self.project_busy(key) {
            self.transcripts.get_mut(&key).unwrap().composer.paused = true;
            return;
        }
        if queued {
            if matches!(self.activity(key), Activity::Running | Activity::Waiting) {
                return;
            }
            self.nav.thread_mut(key).queue.remove(0);
            self.dispatch_prompt(key, item, w, cx);
        } else {
            self.submit_checked(key, item, w, cx);
        }
    }
    pub(super) fn attach(
        &mut self,
        key: ThreadKey,
        paths: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        if view.example.is_some() || self.nav.thread_at(key).removed {
            return;
        }
        let t = self.nav.thread_mut(key);
        for path in paths {
            if !t.attachments.contains(&path) {
                t.attachments.push(path);
            }
        }
        let d = &mut view.composer.draft;
        d.error = None;
        if self.nav.selected_thread().is_some_and(|(k, _)| k == key) {
            d.input.update(cx, |i, cx| i.focus(w, cx));
        }
        self.save_session();
        cx.notify();
    }
    pub(super) fn paste_context(
        &mut self,
        key: ThreadKey,
        item: ClipboardItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .transcripts
            .get(&key)
            .is_none_or(|v| v.example.is_some())
        {
            return;
        }
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    if !matches!(
                        image.format,
                        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Webp | ImageFormat::Gif
                    ) || image.bytes.len() as u64 > MAX_IMAGES
                    {
                        self.transcripts.get_mut(&key).unwrap().composer.draft.error =
                            Some("Paste a PNG, JPEG, WebP or GIF under 16 MiB.".into());
                        cx.notify();
                        return;
                    }
                    let bytes = image.bytes.clone();
                    let suffix = format!(".{}", image.format.extension());
                    let task = cx.background_executor().spawn(async move {
                        let mut f = tempfile::Builder::new()
                            .prefix("helm-paste-")
                            .suffix(&suffix)
                            .tempfile()?;
                        f.write_all(&bytes)?;
                        Ok::<_, std::io::Error>(f.into_temp_path())
                    });
                    cx.spawn_in(w, async move |s, cx| {
                        let result = task.await;
                        let _ = s.update_in(cx, |s, w, cx| {
                            let Some(view) = s.transcripts.get_mut(&key) else {
                                return;
                            };
                            match result {
                                Ok(file) => {
                                    let path = file.to_path_buf();
                                    view.composer.pasted.push(file);
                                    s.attach(key, vec![path], w, cx);
                                }
                                Err(_) => {
                                    view.composer.draft.error =
                                        Some("Could not save clipboard image.".into());
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .detach();
                    return;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach(key, paths.paths().to_vec(), w, cx);
                    return;
                }
                _ => {}
            }
        }
        if let Some(text) = item.text() {
            self.insert_prompt(key, &text, w, cx);
        }
    }
    pub(super) fn add_context(
        &mut self,
        key: ThreadKey,
        action: ContextAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.selected_thread().is_none_or(|(k, _)| k != key) {
            return;
        }
        use ContextAction::*;
        match action {
            Files | Images | Folders => {
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: action != Folders,
                    directories: action == Folders,
                    multiple: true,
                    prompt: Some("Attach".into()),
                });
                cx.spawn_in(w, async move |s, cx| {
                    let paths = paths.await;
                    let _ = s.update_in(cx, |s, w, cx| match paths {
                        Ok(Ok(Some(paths)))
                            if action == Images && paths.iter().any(|p| !is_image(p)) =>
                        {
                            if let Some(view) = s.transcripts.get_mut(&key) {
                                view.composer.draft.error =
                                    Some("Select PNG, JPEG, WebP or GIF images.".into());
                                cx.notify();
                            }
                        }
                        Ok(Ok(Some(paths))) => s.attach(key, paths, w, cx),
                        Ok(Ok(None)) => {}
                        _ => {
                            if let Some(v) = s.transcripts.get_mut(&key) {
                                v.composer.draft.error = Some(
                                    "File picker unavailable. Drop files here instead.".into(),
                                );
                                cx.notify();
                            }
                        }
                    });
                })
                .detach();
            }
            Clipboard => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.paste_context(key, item, w, cx);
                }
            }
            Mention => self.insert_prompt(key, "@", w, cx),
            Changes | Diff | Branch => {
                let Some((repo, selected)) =
                    self.git_panel.as_ref().and_then(|p| p.read(cx).context())
                else {
                    return;
                };
                if action == Diff {
                    let Some(change) = selected.cloned() else {
                        return;
                    };
                    let root = repo.root.clone();
                    let task = cx
                        .background_executor()
                        .spawn(async move { helm_core::git::patch(&root, &change) });
                    cx.spawn_in(w, async move |s, cx| {
                        let result = task.await;
                        let _ = s.update_in(cx, |s, w, cx| {
                            if s.nav.selected_thread().is_none_or(|(k, _)| k != key) {
                                return;
                            }
                            match result {
                                Ok(patch) => s.insert_prompt(
                                    key,
                                    &format!("\n```diff\n{patch}\n```\n"),
                                    w,
                                    cx,
                                ),
                                Err(e) => {
                                    s.transcripts.get_mut(&key).unwrap().composer.draft.error =
                                        Some(e);
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .detach();
                } else {
                    let mut text = format!("\nGit branch · {}\n", repo.branch);
                    if action == Changes {
                        for change in &repo.changes {
                            text.push_str(&format!(
                                "{} {}\n",
                                change.status,
                                change.path.display()
                            ));
                        }
                    }
                    self.insert_prompt(key, &text, w, cx);
                }
            }
            TerminalOutput => {
                if let Some(term) = self.project_terminal(&self.nav.directory(key)) {
                    let text = term.read(cx).visible_text();
                    self.insert_prompt(key, &format!("\nTerminal output\n{text}\n"), w, cx);
                }
            }
            _ => {
                let d = &mut self.transcripts.get_mut(&key).unwrap().composer.draft;
                d.cursor = 0;
                d.dismissed = false;
                d.overlay = Some(match action {
                    Manage => Overlay::Context,
                    History => Overlay::History,
                    _ => Overlay::Usage,
                });
                if action == History {
                    d.history.update(cx, |i, cx| {
                        i.set_value("", w, cx);
                        i.focus(w, cx);
                    });
                } else {
                    d.input.update(cx, |i, cx| i.focus(w, cx));
                }
                cx.notify();
            }
        }
    }
    pub(super) fn context_button(&self, key: ThreadKey, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let repo = self.git_panel.as_ref().and_then(|p| p.read(cx).context());
        let git = repo.is_some();
        let diff = repo.is_some_and(|(_, c)| c.is_some());
        let shell = self.project_terminal(&self.nav.directory(key)).is_some();
        Button::new("attach")
            .compact()
            .ghost()
            .icon(Glyph::Plus)
            .tooltip("Add context")
            .dropdown_menu(move |mut menu, _, _| {
                use ContextAction::*;
                for (action, label) in [
                    (Files, "Attach files"),
                    (Images, "Attach images"),
                    (Folders, "Attach folders"),
                    (Clipboard, "Paste from clipboard"),
                    (Mention, "Mention file or folder"),
                    (Changes, "Add Git changes"),
                    (Diff, "Add selected diff"),
                    (Branch, "Add branch information"),
                    (TerminalOutput, "Add terminal output"),
                    (Manage, "Manage context"),
                    (History, "Prompt history"),
                    (Usage, "Context usage"),
                ] {
                    if matches!(action, Changes | Manage) {
                        menu = menu.separator();
                    }
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .disabled(match action {
                                Changes | Branch => !git,
                                Diff => !diff,
                                TerminalOutput => !shell,
                                _ => false,
                            })
                            .on_click(move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| s.add_context(key, action, w, cx));
                            }),
                    );
                }
                menu
            })
    }
    fn select_permission(
        &mut self,
        key: ThreadKey,
        provider: ProviderKind,
        mode: PermissionMode,
        cx: &mut Context<Self>,
    ) {
        if self
            .nav
            .selected_thread()
            .is_none_or(|(k, t)| k != key || t.provider != provider)
        {
            return;
        }
        self.nav.thread_mut(key).set_permissions(mode);
        self.save_session();
        cx.notify();
    }

    pub(super) fn permission_button(&self, key: ThreadKey, cx: &Context<Self>) -> impl IntoElement {
        use PermissionMode::*;
        let t = self.nav.thread_at(key);
        let current = t.permissions;
        let provider = t.provider;
        let owner = cx.weak_entity();
        let choices: &[_] = match provider {
            ProviderKind::Codex => &[
                (ReadOnly, "Read only · no writes"),
                (Ask, "Ask when needed · workspace write"),
                (Auto, "Auto approve · stay in sandbox"),
                (FullAccess, "Full access · no sandbox…"),
            ],
            ProviderKind::OpenCode => &[
                (Ask, "Ask when needed · OpenCode rules"),
                (OpenCodeApproveAll, "Approve all requests…"),
            ],
        };
        Button::new("policy")
            .compact()
            .ghost()
            .icon(Glyph::Shield)
            .label(permission_label(current))
            .tooltip("Permissions for new prompts in this thread. Running turns keep their permissions.")
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.label("Thread permissions");
                for &(mode, label) in choices {
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(current == mode).on_click(
                        move |_, w, cx| {
                            let warning = match mode {
                                FullAccess => "Codex can run commands, use the network and change files outside this project without asking.",
                                OpenCodeApproveAll => "Helm will allow every OpenCode permission request, including commands and access outside this project. OpenCode rules still apply.",
                                _ => {
                                    let _ = owner.update(cx, |s,cx| s.select_permission(key, provider, mode, cx));
                                    return;
                                }
                            };
                            if current == mode { return; }
                            let owner = owner.clone();
                            w.open_alert_dialog(cx, move |d, _, _| {
                                let owner = owner.clone();
                                d.centered().confirm()
                                    .title(format!("Enable {}?", permission_label(mode)))
                                    .description(format!("{warning} Applies to new prompts in this thread until you change permissions or restart Helm."))
                                    .button_props(DialogButtonProps::default().ok_text(permission_label(mode)))
                                    .on_ok(move |_, _, cx| {
                                        let _ = owner.update(cx, |s,cx| s.select_permission(key, provider, mode, cx));
                                        true
                                    })
                            });
                        },
                    ));
                }
                menu
            })
    }
    pub(super) fn context_strip(&self, key: ThreadKey, cx: &Context<Self>) -> Div {
        let t = self.nav.thread_at(key);
        let d = &self.transcripts[&key].composer.draft;
        let c = &cx.theme().colors;
        let manage = d.overlay == Some(Overlay::Context);
        let mut panel = v_flex();
        if matches!(d.overlay, Some(Overlay::Context | Overlay::Usage)) || d.preview.is_some() {
            let title = if d.preview.is_some() {
                "Image preview"
            } else if manage {
                "Manage context"
            } else {
                "Context usage"
            };
            panel = panel.child(
                h_flex()
                    .p(theme::ROW_INSET)
                    .justify_between()
                    .child(theme::section_label(title, cx))
                    .child(
                        Button::new("close-context")
                            .compact()
                            .ghost()
                            .icon(IconName::Close)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let d = &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                                d.overlay = None;
                                d.preview = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(path) = &d.preview {
            let images: Vec<_> = t.attachments.iter().filter(|p| is_image(p)).collect();
            let pos = images.iter().position(|p| *p == path).unwrap_or_default();
            let mut toolbar = h_flex().gap(px(4.)).px(px(8.)).child(
                div().flex_1().min_w_0().truncate().child(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
            );
            for (i, icon) in [
                Glyph::ChevronLeft,
                Glyph::ChevronRight,
                Glyph::Minus,
                Glyph::Plus,
                Glyph::Maximize,
            ]
            .into_iter()
            .enumerate()
            {
                let next = match i {
                    0 => pos.saturating_sub(1),
                    1 => pos + 1,
                    _ => pos,
                };
                let target = images.get(next).map(|p| p.to_path_buf());
                toolbar = toolbar.child(
                    Button::new(("image-action", i))
                        .compact()
                        .ghost()
                        .icon(icon)
                        .tooltip(["Previous", "Next", "Zoom out", "Zoom in", "Fit"][i])
                        .disabled(match i {
                            0 => pos == 0,
                            1 => target.is_none(),
                            2 => d.zoom <= 1,
                            3 => d.zoom >= 4,
                            _ => false,
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let d = &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                            d.zoom = match i {
                                2 => d.zoom.saturating_sub(1).max(1),
                                3 => (d.zoom + 1).min(4),
                                _ => 1,
                            };
                            d.preview = target.clone();
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(toolbar).child(
                div()
                    .id("image-window")
                    .w_full()
                    .h(px(220.))
                    .overflow_scroll()
                    .child(
                        img(path.clone())
                            .flex_shrink_0()
                            .w(relative(d.zoom as f32))
                            .h(px(220. * d.zoom as f32))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }
        if d.overlay == Some(Overlay::Usage) {
            let mut lines = vec![];
            if let Some(u) = &t.usage {
                if let Some((used, total)) = u.context {
                    lines.push(format!(
                        "{used} / {total} tokens · {} remaining",
                        total.saturating_sub(used)
                    ));
                }
                lines.push(format!(
                    "Input {} · Output {} · Cache read {} · Cache write {}",
                    u.input, u.output, u.cache_read, u.cache_write
                ));
                if let Some(cost) = u.cost_usd {
                    lines.push(format!("Reported cost · ${cost:.4}"));
                }
            } else {
                lines.push("No usage reported yet.".into());
            }
            panel = panel.child(
                div()
                    .p(px(8.))
                    .text_color(c.muted_foreground)
                    .child(lines.join("\n")),
            );
        }
        if !t.attachments.is_empty() || manage {
            let mut chips = h_flex()
                .id("context-files")
                .flex_wrap()
                .max_h(px(145.))
                .overflow_y_scroll()
                .gap(theme::CONTROL_GAP)
                .p(theme::ROW_INSET);
            for (i, path) in t.attachments.iter().enumerate() {
                let p = path.clone();
                let name = if manage {
                    path.display().to_string()
                } else {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                };
                chips = chips.child(
                    h_flex()
                        .p(px(3.))
                        .bg(c.sidebar)
                        .border_1()
                        .border_color(c.border.opacity(0.7))
                        .rounded(theme::CONTROL_RADIUS)
                        .gap(theme::CONTROL_GAP)
                        .when(is_image(path), |r| {
                            r.child(
                                div()
                                    .id(("image", i))
                                    .cursor_pointer()
                                    .child(
                                        img(path.clone())
                                            .w(px(72.))
                                            .h(px(56.))
                                            .object_fit(ObjectFit::Contain),
                                    )
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let draft = &mut s
                                            .transcripts
                                            .get_mut(&key)
                                            .unwrap()
                                            .composer
                                            .draft;
                                        draft.zoom = 1;
                                        draft.preview = Some(p.clone());
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            div()
                                .max_w(px(if manage { 260. } else { 125. }))
                                .truncate()
                                .text_size(theme::scaled(12.))
                                .child(name),
                        )
                        .child(
                            Button::new(("detach", i))
                                .compact()
                                .ghost()
                                .icon(Glyph::X)
                                .tooltip(format!("Remove {}", path.display()))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let t = s.nav.thread_mut(key);
                                    if i < t.attachments.len() {
                                        t.attachments.remove(i);
                                    }
                                    let d =
                                        &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                                    d.preview = None;
                                    d.error = None;
                                    s.save_session();
                                    cx.notify();
                                })),
                        ),
                );
            }
            panel = panel.child(chips).child(
                h_flex()
                    .px(px(8.))
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(theme::scaled(11.))
                            .text_color(c.muted_foreground)
                            .child("Files and folders use paths · Images send content"),
                    )
                    .child(
                        Button::new("clear-files")
                            .ghost()
                            .compact()
                            .label("Clear all")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.nav.thread_mut(key).attachments.clear();
                                let d = &mut s.transcripts.get_mut(&key).unwrap().composer.draft;
                                d.error = None;
                                d.preview = None;
                                s.save_session();
                                cx.notify();
                            })),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::check_files;
    #[test]
    fn preflight_rejects_missing_unsupported_and_oversized_images() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("screen.PNG")];
        assert!(check_files(&paths, None).is_some());
        let file = std::fs::File::create(&paths[0]).unwrap();
        assert!(check_files(&paths, Some(false)).is_some());
        assert!(check_files(&paths, Some(true)).is_none());
        file.set_len(17 * 1024 * 1024).unwrap();
        assert!(check_files(&paths, Some(true)).is_some());
    }
}
