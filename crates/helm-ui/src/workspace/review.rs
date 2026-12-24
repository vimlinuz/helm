mod reveal;
mod tree;
use super::*;
use gpui_kit::component::{
    Disableable,
    clipboard::Clipboard,
    diff::{Diff, DiffFile, DiffMode, DiffState},
    input::{Input, InputEvent, InputState},
};
use helm_core::git::{self, Action, Change, Repository};
use std::path::PathBuf;

pub(super) enum GitCommand {
    Refresh,
    ToggleStage(Change),
    PrepareCommit,
}

impl Workspace {
    pub(super) fn run_git_command(
        &mut self,
        command: &GitCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.git_panel.clone() else {
            return;
        };
        self.cancel(w, cx);
        self.review = true;
        panel.update(cx, |panel, cx| {
            if panel.busy {
                w.push_notification("Git is busy. Try again in a moment.", cx);
                return;
            }
            match command {
                GitCommand::Refresh => panel.refresh(None, w, cx),
                GitCommand::ToggleStage(change) => {
                    if panel.context().and_then(|(_, c)| c) != Some(change) {
                        w.push_notification("The selected change has moved. Select it again.", cx);
                        return;
                    }
                    let action = if change.staged {
                        Action::Unstage(change.clone())
                    } else {
                        Action::Stage(change.clone())
                    };
                    panel.refresh(Some(action), w, cx);
                }
                GitCommand::PrepareCommit => {
                    if panel.files {
                        panel.set_files_mode(false, cx);
                        panel.select(Some(0), cx);
                    }
                    panel.message.update(cx, |input, cx| input.focus(w, cx));
                }
            }
        });
    }

    pub(super) fn preview_file(
        &mut self,
        path: &std::path::Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.git_panel else {
            return;
        };
        if panel.read(cx).busy {
            w.push_notification("Git is refreshing. Try again in a moment.", cx);
            return;
        }
        if !panel.update(cx, |panel, cx| panel.preview_path(path, w, cx)) {
            w.push_notification("File no longer listed. Refresh the repository.", cx);
            return;
        }
        self.review = true;
        self.expanded = true;
        self.cancel(w, cx);
    }

    pub(super) fn review_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = self.nav.current().project() else {
            self.git_panel = None;
            self.expanded = false;
            return side_panel("Changes", "No repository selected", cx).into_any_element();
        };
        let path = &project.path;
        if self
            .git_panel
            .as_ref()
            .is_none_or(|p| p.read(cx).project != *path)
        {
            self.git_panel = Some(cx.new(|cx| Review::new(path.clone(), w, cx)));
        }
        let panel = self.git_panel.as_ref().unwrap();
        if panel.read(cx).expanded != self.expanded {
            panel.update(cx, |panel, cx| {
                panel.expanded = self.expanded;
                // Reflow the split columns after the new viewport has been painted.
                cx.on_next_frame(w, |_, _, cx| cx.notify());
                cx.notify();
            });
        }
        panel.clone().into_any_element()
    }
}

pub(super) struct Review {
    project: PathBuf,
    repo: Option<Repository>,
    files: bool,
    tree: tree::Tree,
    expanded: bool,
    split: bool,
    selected: Option<usize>,
    filter: Entity<InputState>,
    message: Entity<InputState>,
    diff: Entity<DiffState>,
    busy: bool,
    confirm: bool,
    error: Option<String>,
    notice: Option<String>,
    request: u64,
    scroll: ScrollHandle,
}

impl Review {
    pub(super) fn git_commands(&self) -> Vec<(String, GitCommand)> {
        if self.busy {
            return vec![];
        }
        let mut commands = vec![("Git · Refresh changes".into(), GitCommand::Refresh)];
        if let Some((repo, selected)) = self.context() {
            if let Some(change) = selected.filter(|change| change.status != 'U') {
                let verb = if change.staged { "Unstage" } else { "Stage" };
                commands.push((
                    format!("Git · {verb} {}", change.path.display()),
                    GitCommand::ToggleStage(change.clone()),
                ));
            }
            if repo.changes.iter().any(|change| change.staged) {
                commands.push((
                    "Git · Commit staged changes…".into(),
                    GitCommand::PrepareCommit,
                ));
            }
        }
        commands
    }

    fn set_files_mode(&mut self, files: bool, cx: &mut Context<Self>) {
        self.files = files;
        self.scroll.set_offset(Point::default());
        self.diff.update(cx, |d, cx| {
            d.set_mode(
                if !files && self.split {
                    DiffMode::Split
                } else {
                    DiffMode::Unified
                },
                cx,
            )
        });
    }

    fn preview_path(
        &mut self,
        path: &std::path::Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self
            .repo
            .as_ref()
            .and_then(|repo| repo.files.binary_search_by(|p| p.as_path().cmp(path)).ok())
        else {
            return false;
        };
        self.set_files_mode(true, cx);
        self.filter.update(cx, |input, cx| {
            input.set_value(path.display().to_string(), w, cx)
        });
        self.select(Some(index), cx);
        true
    }

    pub(super) fn context(&self) -> Option<(&Repository, Option<&Change>)> {
        let repo = self.repo.as_ref()?;
        Some((
            repo,
            self.selected
                .filter(|_| !self.files)
                .and_then(|i| repo.changes.get(i)),
        ))
    }

    fn new(project: PathBuf, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder("Find a file…"));
        let message = cx.new(|cx| InputState::new(w, cx).placeholder("Commit message"));
        cx.subscribe(&filter, |this, _, e, cx| {
            if matches!(e, InputEvent::Change) {
                this.tree.reset_scroll();
                this.rebuild_tree(cx);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&message, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let diff = cx.new(|cx| DiffState::new([], cx));
        cx.observe(&diff, |_, _, cx| cx.notify()).detach();
        let mut panel = Self {
            project,
            repo: None,
            files: false,
            tree: tree::Tree::default(),
            expanded: false,
            split: false,
            selected: None,
            filter,
            message,
            diff,
            busy: false,
            confirm: false,
            error: None,
            notice: None,
            request: 0,
            scroll: ScrollHandle::new(),
        };
        panel.refresh(None, w, cx);
        panel
    }

    pub(super) fn refresh(
        &mut self,
        action: Option<Action>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.confirm = false;
        self.request += 1;
        self.error = None;
        let project = self.project.clone();
        let root = self.repo.as_ref().map(|r| r.root.clone());
        let feedback = action.as_ref().map(|a| match a {
            Action::Stage(_) => ("File staged", "Could not stage file"),
            Action::Unstage(_) => ("File unstaged", "Could not unstage file"),
            Action::Discard(_) => ("Unstaged changes discarded", "Could not discard changes"),
            Action::Commit(_) => ("Commit created", "Commit failed"),
        });
        let commit = matches!(action, Some(Action::Commit(_)));
        let task = cx.background_executor().spawn(async move {
            let result = match (root, action) {
                (Some(root), Some(action)) => git::apply(&root, action),
                _ => Ok(()),
            };
            (
                result,
                Repository::load(&project).map(|repo| {
                    let index = tree::Directory::index(&repo.files);
                    (repo, index)
                }),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let (result, repo) = task.await;
            if let Some((success, failure)) = feedback {
                let toast = git_toast(result.is_ok(), success, failure);
                let _ = cx.update(|w, cx| w.push_notification(toast, cx));
            }
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                if result.is_ok() && commit {
                    this.message.update(cx, |s, cx| s.set_value("", w, cx));
                }
                this.error = result.err();
                match repo {
                    Ok((repo, tree)) => {
                        let old = this.repo.as_ref().zip(this.selected);
                        let index = old.and_then(|(prev, i)| {
                            if this.files {
                                let file = prev.files.get(i)?;
                                repo.files.iter().position(|p| p == file)
                            } else {
                                let file = prev.changes.get(i)?;
                                repo.changes
                                    .iter()
                                    .position(|c| c.staged == file.staged && c.path == file.path)
                            }
                        });
                        this.repo = Some(repo);
                        this.tree.replace(tree);
                        this.rebuild_tree(cx);
                        this.select(index.or_else(|| (!this.files).then_some(0)), cx);
                    }
                    Err(e) => {
                        this.repo = None;
                        this.error = Some(e);
                        this.selected = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn select(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.confirm = false;
        self.request += 1;
        self.selected = None;
        self.notice = None;
        cx.notify();
        let Some(repo) = &self.repo else { return };
        let Some(i) = index else { return };
        let (file, change) = if self.files {
            let Some(file) = repo.files.get(i) else {
                return;
            };
            (file.clone(), None)
        } else {
            let Some(change) = repo.changes.get(i) else {
                return;
            };
            (change.path.clone(), Some(change.clone()))
        };
        self.selected = Some(i);
        let request = self.request;
        let root = repo.root.clone();
        self.notice = Some("Loading…".into());
        let task = cx.background_executor().spawn(async move {
            if let Some(change) = change {
                let patch = git::patch(&root, &change)?;
                if patch.is_empty() {
                    return Err("No text changes".to_owned());
                }
                DiffFile::parse(&patch).map_err(|_| "Cannot display this patch".to_owned())
            } else {
                let text = git::source(&root, &file)?;
                Ok(vec![DiffFile::unchanged(file.display().to_string(), &text)])
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if request != this.request {
                    return;
                }
                this.notice = match result {
                    Ok(files) if files.is_empty() => Some("No text changes".into()),
                    Ok(files) => {
                        this.diff.update(cx, |d, cx| {
                            d.set_files(files.into_iter().map(crate::syntax::detect_language), cx);
                        });
                        None
                    }
                    Err(e) => Some(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let c = &cx.theme().colors;
        let mut bar = h_flex()
            .h(px(34.))
            .flex_shrink_0()
            .px(theme::ROW_INSET)
            .border_b_1()
            .border_color(c.border);
        for (files, label) in [(false, "Changes"), (true, "Files")] {
            bar = bar.child(
                div()
                    .when(self.files == files, |d| {
                        d.border_b_2().border_color(c.primary)
                    })
                    .child(
                        Button::new(label)
                            .ghost()
                            .compact()
                            .label(label)
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.files == files {
                                    return;
                                }
                                this.set_files_mode(files, cx);
                                this.select((!files).then_some(0), cx);
                            })),
                    ),
            );
        }
        bar = bar.child(div().flex_1());
        if !self.files && self.selected.is_some() {
            for (next, icon, label) in [
                (false, IconName::ArrowUp, "Previous change"),
                (true, IconName::ArrowDown, "Next change"),
            ] {
                bar = bar.child(
                    Button::new(label)
                        .ghost()
                        .compact()
                        .icon(icon)
                        .tooltip(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.diff.update(cx, |d, cx| {
                                if next {
                                    d.next_change(cx)
                                } else {
                                    d.previous_change(cx)
                                }
                            })
                        })),
                );
            }
        }
        bar.child(
            Button::new("refresh")
                .ghost()
                .compact()
                .icon(IconName::RefreshCw)
                .tooltip("Refresh repository")
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, w, cx| this.refresh(None, w, cx))),
        )
        .child(
            Button::new("expand")
                .ghost()
                .compact()
                .icon(if self.expanded {
                    IconName::Minimize
                } else {
                    IconName::Maximize
                })
                .tooltip(if self.expanded {
                    "Restore workspace"
                } else {
                    "Expand review"
                })
                .on_click(|_, w, cx| w.dispatch_action(Box::new(ExpandReview), cx)),
        )
    }

    fn file_list(&self, repo: &Repository, cx: &Context<Self>) -> Div {
        let c = &cx.theme().colors;
        let mut list = v_flex()
            .id("review-files")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .when(self.expanded, |d| d.flex_1().min_h_0())
            .when(!self.expanded, |d| d.max_h(px(168.)))
            .px(theme::ROW_INSET);
        let mut last = None;
        let (mut plus, mut minus) = (0, 0);
        for (i, change) in repo.changes.iter().enumerate() {
            if last != Some(change.staged) {
                last = Some(change.staged);
                list = list.child(div().py(theme::CONTROL_GAP).px(theme::ROW_INSET).child(
                    theme::section_label(if change.staged { "Staged" } else { "Unstaged" }, cx),
                ));
            }
            if let Some((a, d)) = change.counts {
                plus += a;
                minus += d;
            }
            let name = if let Some(old) = &change.old {
                format!("{} → {}", old.display(), change.path.display())
            } else {
                change.path.display().to_string()
            };
            list = list.child(self.row(i, name, Some(change), cx));
        }
        let staged = repo.changes.iter().any(|c| c.staged);
        v_flex()
            .when(self.expanded, |d| d.flex_1().min_h_0())
            .child(
                h_flex()
                    .px(px(10.))
                    .gap(theme::CONTROL_GAP)
                    .h(theme::ROW_HEIGHT)
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(c.border.opacity(0.7))
                    .child(div().flex_1().truncate().child(repo.branch.clone()))
                    .child(theme::badge(
                        format!("{} changes", repo.changes.len()),
                        c.muted_foreground,
                        c.muted_foreground,
                    ))
                    .child(div().text_color(c.success).child(format!("+{plus}")))
                    .child(div().text_color(c.danger).child(format!("−{minus}"))),
            )
            .child(list)
            .when(staged, |d| {
                d.child(
                    h_flex()
                        .p(theme::ROW_INSET)
                        .gap(theme::CONTROL_GAP)
                        .flex_shrink_0()
                        .child(div().flex_1().min_w_0().child(Input::new(&self.message)))
                        .child(
                            Button::new("commit")
                                .compact()
                                .label("Commit staged")
                                .disabled(
                                    self.busy || self.message.read(cx).value().trim().is_empty(),
                                )
                                .on_click(cx.listener(|this, _, w, cx| {
                                    let message = this.message.read(cx).value().to_string();
                                    this.refresh(Some(Action::Commit(message)), w, cx);
                                })),
                        ),
                )
            })
    }

    fn row(
        &self,
        i: usize,
        label: String,
        change: Option<&Change>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let c = &cx.theme().colors;
        let mut row = h_flex()
            .gap(theme::CONTROL_GAP)
            .w_full()
            .min_w_0()
            .font_family(theme::CODE)
            .text_size(theme::scaled(12.));
        if let Some(change) = change {
            row = row.child(
                div()
                    .text_color(match change.status {
                        'D' => c.danger,
                        'A' | '?' => c.success,
                        _ => c.warning,
                    })
                    .child(change.status.to_string()),
            );
        }
        row = row.child(div().flex_1().min_w_0().truncate().child(label.clone()));
        if let Some((a, d)) = change.and_then(|c| c.counts) {
            row = row
                .child(div().text_color(c.success).child(format!("+{a}")))
                .child(div().text_color(c.danger).child(format!("−{d}")));
        }
        Button::new(("file", i))
            .compact()
            .ghost()
            .w_full()
            .flex_shrink_0()
            .when(self.selected == Some(i), |b| {
                b.bg(theme::row_selected(cx))
                    .border_1()
                    .border_color(c.border.opacity(0.7))
                    .font_weight(FontWeight::MEDIUM)
            })
            .child(row)
            .tooltip(label)
            .disabled(self.busy)
            .on_click(cx.listener(move |this, _, _, cx| this.select(Some(i), cx)))
    }

    fn actions(&self, repo: &Repository, change: &Change, cx: &Context<Self>) -> Div {
        let staged = change.staged;
        let target = change.clone();
        let discard = target.clone();
        let c = &cx.theme().colors;
        if self.confirm {
            return v_flex()
                .p(theme::INSET)
                .gap(theme::CONTROL_GAP)
                .bg(c.warning.opacity(0.12))
                .rounded(theme::CONTROL_RADIUS)
                .child(format!("Discard all unstaged edits to {:?}?", target.path))
                .child(
                    h_flex()
                        .gap(theme::CONTROL_GAP)
                        .child(Button::new("cancel").compact().label("Cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.confirm = false;
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("confirm")
                                .danger()
                                .compact()
                                .label("Discard edits")
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.refresh(Some(Action::Discard(discard.clone())), w, cx)
                                })),
                        ),
                );
        }
        h_flex()
            .px(px(6.))
            .py(px(4.))
            .gap(px(4.))
            .flex_wrap()
            .flex_shrink_0()
            .child(
                Button::new("mode")
                    .compact()
                    .ghost()
                    .label(if self.split { "Unified" } else { "Split" })
                    .tooltip("Change diff layout")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.split = !this.split;
                        this.diff.update(cx, |d, cx| {
                            d.set_mode(
                                if this.split {
                                    DiffMode::Split
                                } else {
                                    DiffMode::Unified
                                },
                                cx,
                            )
                        });
                        cx.notify();
                    })),
            )
            .child(reveal::button(repo.root.join(&change.path), cx))
            .when_some(change.path.to_str(), |row, path| {
                row.child(
                    Clipboard::new(SharedString::from(format!("copy-diff-path-{path}")))
                        .value(path.to_owned())
                        .tooltip("Copy relative file path")
                        .accessibility_label("Copy relative file path"),
                )
            })
            .child(div().flex_1())
            .when(!staged && matches!(change.status, 'M' | 'D'), |d| {
                d.child(
                    Button::new("discard")
                        .ghost()
                        .compact()
                        .label("Discard…")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = true;
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("stage")
                    .compact()
                    .label(if staged { "Unstage" } else { "Stage" })
                    .disabled(self.busy || change.status == 'U')
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.refresh(
                            Some(if staged {
                                Action::Unstage(target.clone())
                            } else {
                                Action::Stage(target.clone())
                            }),
                            w,
                            cx,
                        );
                    })),
            )
    }

    fn preview(&self, repo: &Repository, cx: &Context<Self>) -> Div {
        let c = &cx.theme().colors;
        let mut body = v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .border_t_1()
            .border_color(c.border);
        let Some(i) = self.selected else {
            return body.child(theme::empty_state(
                if self.files {
                    "Select a file to preview"
                } else {
                    "Working tree clean. Refresh after editing files outside Helm."
                },
                cx,
            ));
        };
        if self.files {
            let file = repo.files[i].display().to_string();
            body = body.child(
                h_flex()
                    .p(px(8.))
                    .gap(px(6.))
                    .child(reveal::button(repo.root.join(&repo.files[i]), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::CODE)
                            .child(file),
                    ),
            );
        } else {
            body = body.child(self.actions(repo, &repo.changes[i], cx));
        }
        if let Some(notice) = &self.notice {
            return body.child(div().p(px(12.)).child(notice.clone()));
        }
        body.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(theme::CODE)
                .text_size(theme::scaled(13.))
                .child(
                    Diff::new(&self.diff)
                        .header_visible(false)
                        .soft_wrap(true)
                        .line_number(true)
                        .syntax_highlight(true)
                        .size_full(),
                ),
        )
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &cx.theme().colors;
        let mut pane = v_flex().size_full().bg(c.sidebar).child(self.toolbar(cx));
        if let Some(repo) = &self.repo
            && repo.root != self.project
        {
            pane = pane.child(
                div()
                    .p(px(6.))
                    .text_color(c.muted_foreground)
                    .child(format!("Repository · {}", repo.root.display())),
            );
        }
        if let Some(err) = &self.error {
            pane = pane.child(
                div()
                    .mx(theme::ROW_INSET)
                    .mt(theme::CONTROL_GAP)
                    .p(theme::ROW_INSET)
                    .rounded(theme::CONTROL_RADIUS)
                    .bg(c.warning.opacity(0.12))
                    .max_h(px(96.))
                    .overflow_hidden()
                    .text_color(c.warning)
                    .child(err.clone()),
            );
        }
        if self.busy {
            pane = pane.child(
                div()
                    .px(px(10.))
                    .py(theme::CONTROL_GAP)
                    .text_color(c.muted_foreground)
                    .text_size(theme::scaled(11.))
                    .child("Reading repository…"),
            );
        }
        if let Some(repo) = &self.repo {
            let preview = self.preview(repo, cx);
            if self.files {
                let split = split_panels(if self.expanded {
                    "files-wide"
                } else {
                    "files-docked"
                })
                .child(
                    resizable_panel()
                        .size(px(if self.expanded { 280. } else { 148. }))
                        .fixed()
                        .size_range(px(100.)..px(540.))
                        .child(self.browser(cx)),
                )
                .child(
                    resizable_panel()
                        .size_range(px(140.)..Pixels::MAX)
                        .child(preview.h_full()),
                );
                return pane.child(div().flex_1().min_h_0().child(split));
            }
            let files = self.file_list(repo, cx);
            pane = if self.expanded {
                pane.child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            v_flex()
                                .w(px(320.))
                                .h_full()
                                .border_r_1()
                                .border_color(c.border)
                                .child(files),
                        )
                        .child(preview.h_full()),
                )
            } else {
                pane.child(files).child(preview)
            };
        }
        pane
    }
}
