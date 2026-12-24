use super::*;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::kbd::Kbd;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(super) struct RecentCommands(Vec<String>);

impl RecentCommands {
    fn record(&mut self, label: &str) {
        self.0.retain(|old| old != label);
        self.0.insert(0, label.to_owned());
        self.0.truncate(5);
    }

    fn promote(&self, commands: &mut [Entry]) {
        let mut front = 0;
        for label in &self.0 {
            if let Some(offset) = commands[front..]
                .iter()
                .position(|entry| &entry.label == label)
            {
                commands[front..=front + offset].rotate_right(1);
                commands[front].recent = true;
                front += 1;
            }
        }
    }
}

struct Entry {
    recent: bool,
    label: String,
    search: String,
    target: Target,
}

enum Target {
    Theme(bool),
    RunTerminal,
    Git(review::GitCommand),
    Model(sidebar::ThreadKey, picker::Choice),
    File(std::path::PathBuf),
    Thread(sidebar::ThreadKey),
    Location(usize, Option<usize>),
    Command(Box<dyn Action>),
}

impl Entry {
    fn row(&self, focus: &FocusHandle, w: &Window) -> CommandItem {
        let label = if self.recent {
            format!("{}  ·  Recent", self.label)
        } else {
            self.label.clone()
        };
        // Attaching the action to CommandItem would dispatch it before dismissal.
        if let Target::Command(action) = &self.target
            && let Some(binding) = Kbd::binding_for_action_in(action.as_ref(), focus, w)
        {
            return CommandItem::new().child(move |_, _| {
                h_flex()
                    .w_full()
                    .gap(theme::CONTROL_GAP)
                    .text_size(theme::scaled(12.))
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .child(binding.clone())
            });
        }
        CommandItem::new().label(label)
    }

    fn new(label: String, target: Target) -> Self {
        Self {
            recent: false,
            search: label.to_lowercase(),
            label,
            target,
        }
    }
}

// Exact labels, prefixes and substrings outrank gapped subsequences.
fn score(label: &str, query: &str) -> Option<(u8, usize, usize)> {
    if let Some(start) = label.find(query) {
        let tier = if label == query {
            0
        } else if start == 0 {
            1
        } else {
            2
        };
        return Some((tier, start, label.len()));
    }
    let mut rest = label;
    let mut gaps = 0;
    let mut start = 0;
    for (i, ch) in query.chars().enumerate() {
        let offset = rest.find(ch)?;
        if i == 0 {
            start = offset;
        } else {
            gaps += offset;
        }
        rest = &rest[offset + ch.len_utf8()..];
    }
    Some((3, gaps, start))
}

// The command widget measures every row, including those outside the viewport.
const MAX_RESULTS: usize = 100;

fn ranked(entries: &[Entry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len().min(MAX_RESULTS)).collect();
    }
    let mut hits: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, entry)| score(&entry.search, &query).map(|score| (score, i)))
        .collect();
    if hits.len() > MAX_RESULTS {
        hits.select_nth_unstable(MAX_RESULTS);
        hits.truncate(MAX_RESULTS);
    }
    hits.sort_unstable();
    hits.into_iter().map(|(_, i)| i).collect()
}

fn commands(has_project: bool, has_thread: bool) -> Vec<Entry> {
    let mut items: Vec<(&str, Box<dyn Action>)> = vec![
        ("Add project", Box::new(AddProject)),
        ("Search threads", Box::new(SearchThreads)),
        ("Show active agents", Box::new(ActiveAgents)),
        ("Open settings", Box::new(Settings)),
        ("Toggle projects sidebar", Box::new(ToggleSidebar)),
        ("Toggle changes panel", Box::new(ToggleChanges)),
        ("Toggle light or dark theme", Box::new(ToggleTheme)),
        ("Zoom in", Box::new(ZoomIn)),
        ("Zoom out", Box::new(ZoomOut)),
        ("Reset zoom", Box::new(ResetZoom)),
    ];
    if has_project {
        items.insert(0, ("New thread", Box::new(NewThread)));
        items.push((
            "Import conversations from JSON",
            Box::new(ImportConversations),
        ));
        items.push(("Open project in external editor", Box::new(OpenEditor)));
        items.push(("Manage worktrees", Box::new(ProjectTrees)));
        items.push(("Toggle terminal", Box::new(ToggleTerminal)));
    }
    if has_thread {
        items.insert(1, ("Choose provider and model", Box::new(PickModel)));
        items.push(("Search conversation timeline", Box::new(OpenTimeline)));
        items.push(("Find in conversation", Box::new(FindConversation)));
        items.push(("Rename thread", Box::new(RenameThread)));
    }
    items
        .into_iter()
        .map(|(label, action)| Entry::new(label.into(), Target::Command(action)))
        .collect()
}

fn locations(spaces: &[helm_core::navigation::Workspace]) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (s, space) in spaces.iter().enumerate() {
        entries.push(Entry::new(
            format!("Workspace · {}", space.name),
            Target::Location(s, None),
        ));
        for (p, project) in space.projects.iter().enumerate() {
            entries.push(Entry::new(
                format!(
                    "Project · {} · {} · {}",
                    project.name(),
                    space.name,
                    project.path.display()
                ),
                Target::Location(s, Some(p)),
            ));
            for (t, thread) in project.threads.iter().enumerate().rev() {
                if thread.removed {
                    continue;
                }
                let kind = if thread.archived {
                    "Archived thread"
                } else {
                    "Thread"
                };
                entries.push(Entry::new(
                    format!(
                        "{kind} · {} · {} / {} · #{}",
                        thread.title,
                        space.name,
                        project.name(),
                        t + 1
                    ),
                    Target::Thread((s, p, t)),
                ));
            }
        }
    }
    entries
}

fn file_entry(path: &std::path::Path) -> Entry {
    Entry::new(
        format!("File · {}", path.display()),
        Target::File(path.to_owned()),
    )
}

fn navigate(state: &Entity<CommandState>, key: &str, ctrl: bool, w: &mut Window, cx: &mut App) {
    let current = state.read(cx);
    let row = current.selected_index().map_or(0, |index| index.row);
    if let Some(next) = navigation_row(key, ctrl, row, current.matched_count()) {
        state.update(cx, |state, cx| {
            state.set_selected_index(Some(gpui_kit::component::IndexPath::new(next)), w, cx);
        });
        cx.stop_propagation();
        w.prevent_default();
    }
}

fn navigation_row(key: &str, ctrl: bool, row: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match (key, ctrl) {
        ("home", true) => Some(0),
        ("end", true) => Some(last),
        ("pageup", false) => Some(row.saturating_sub(8)),
        ("pagedown", false) => Some((row + 8).min(last)),
        _ => None,
    }
}

impl Workspace {
    pub(super) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if w.has_active_dialog(cx) {
            return;
        }
        self.picker = None;
        let mut entries = commands(
            self.nav.current().project().is_some(),
            self.nav.selected_thread().is_some(),
        );
        entries.push(Entry::new("Use light theme".into(), Target::Theme(true)));
        entries.push(Entry::new("Use dark theme".into(), Target::Theme(false)));
        if self.nav.current().project().is_some() {
            entries.push(Entry::new(
                "Run terminal command…".into(),
                Target::RunTerminal,
            ));
        }
        if let Some(panel) = &self.git_panel {
            entries.extend(
                panel
                    .read(cx)
                    .git_commands()
                    .into_iter()
                    .map(|(label, cmd)| Entry::new(label, Target::Git(cmd))),
            );
        }
        self.recent_commands.promote(&mut entries);
        let command_count = entries.len();
        if let Some((key, _)) = self.nav.selected_thread() {
            entries.extend(
                self.palette_models(key)
                    .into_iter()
                    .map(|(label, choice)| Entry::new(label, Target::Model(key, choice))),
            );
        }
        entries.extend(locations(self.nav.spaces()));
        if let Some((repo, _)) = self
            .git_panel
            .as_ref()
            .and_then(|panel| panel.read(cx).context())
        {
            entries.extend(repo.files.iter().map(|path| file_entry(path)));
        }
        let entries = Rc::new(entries);
        let owner = cx.weak_entity();
        let state = cx.new(|cx| CommandState::new(w, cx));
        let input = state.clone();
        let focus = self.focus.clone();
        let results = Rc::new(RefCell::new(Rc::new(ranked(&entries, ""))));
        w.open_dialog(cx, move |dialog, w, _| {
            let owner = owner.clone();
            let visible = results.borrow().clone();
            let results = results.clone();
            let source = entries.clone();
            let focus = focus.clone();
            let commands = entries.clone();
            // Dispatch on the workspace after dismissal. The dialog owns keyboard focus.
            let list = Command::new(&state)
                .placeholder("Search commands, models, threads or files")
                .max_h(px(320.))
                .filterable(false)
                .on_query(move |query, w, _| {
                    *results.borrow_mut() = Rc::new(ranked(&source, query));
                    w.refresh();
                })
                .items(visible.iter().map(|&i| entries[i].row(&focus, w)))
                .on_confirm(move |index, w, cx| {
                    let Some(&i) = visible.get(index.row) else {
                        return;
                    };
                    w.close_dialog(cx);
                    if i < command_count
                        && !matches!(
                            commands[i].target,
                            Target::Git(review::GitCommand::ToggleStage(_))
                        )
                    {
                        let _ = owner.update(cx, |this, _| {
                            this.recent_commands.record(&commands[i].label)
                        });
                    }
                    match &commands[i].target {
                        Target::Model(key, choice) => {
                            let _ = owner.update(cx, |this, cx| {
                                this.expanded = false;
                                this.cancel(w, cx);
                                this.select_model(*key, choice.clone(), w, cx);
                            });
                        }
                        Target::Theme(light) => {
                            let _ = owner.update(cx, |this, cx| this.set_theme(*light, cx));
                        }
                        Target::RunTerminal => {
                            let _ = owner.update(cx, |this, cx| this.command_dialog(w, cx));
                        }
                        Target::Git(command) => {
                            let _ =
                                owner.update(cx, |this, cx| this.run_git_command(command, w, cx));
                        }
                        Target::File(path) => {
                            let _ = owner.update(cx, |this, cx| this.preview_file(path, w, cx));
                        }
                        Target::Thread(key) => {
                            let _ = owner.update(cx, |this, cx| this.switch_thread(*key, w, cx));
                        }
                        Target::Location(space, project) => {
                            let _ = owner.update(cx, |this, cx| {
                                this.switch_location(*space, *project, w, cx)
                            });
                        }
                        Target::Command(action) => focus.dispatch_action(action.as_ref(), w, cx),
                    }
                });
            // The query field handles Ctrl+Home/End as actions before raw key events.
            let first = state.clone();
            let last = state.clone();
            let pages = state.clone();
            let list = div()
                .capture_action(move |_: &gpui_kit::component::input::MoveToStart, w, cx| {
                    navigate(&first, "home", true, w, cx);
                })
                .capture_action(move |_: &gpui_kit::component::input::MoveToEnd, w, cx| {
                    navigate(&last, "end", true, w, cx);
                })
                .capture_key_down(move |event, w, cx| {
                    let mods = event.keystroke.modifiers;
                    if !mods.alt && !mods.platform && !mods.shift {
                        navigate(&pages, &event.keystroke.key, mods.control, w, cx);
                    }
                })
                .child(list);
            dialog
                .title("Command palette")
                .width(px(500.))
                .centered()
                .child(list)
        });
        w.on_next_frame(move |w, cx| input.update(cx, |state, cx| state.focus(w, cx)));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, commands, locations, ranked, score};
    #[test]
    fn navigation_clamps_and_leaves_text_editing_keys_alone() {
        use super::navigation_row;
        assert_eq!(navigation_row("end", true, 0, 0), None);
        assert_eq!(navigation_row("end", true, 0, 12), Some(11));
        assert_eq!(navigation_row("home", true, 5, 12), Some(0));
        assert_eq!(navigation_row("home", false, 5, 12), None);
        assert_eq!(navigation_row("pagedown", false, 0, 12), Some(8));
        assert_eq!(navigation_row("pagedown", false, 8, 12), Some(11));
        assert_eq!(navigation_row("pageup", false, 3, 12), Some(0));
    }

    #[test]
    fn recent_commands_are_unique_bounded_and_context_sensitive() {
        let mut recent = super::RecentCommands::default();
        for label in [
            "Zoom in",
            "Zoom out",
            "Reset zoom",
            "New thread",
            "Search threads",
            "Open settings",
            "Search threads",
        ] {
            recent.record(label);
        }
        let mut items = commands(false, false);
        recent.promote(&mut items);
        assert_eq!(items[0].label, "Search threads");
        assert_eq!(items[1].label, "Open settings");
        assert_eq!(items.iter().filter(|e| e.recent).count(), 4);
        assert_eq!(items[4].label, "Add project");
        assert!(!items.iter().any(|e| e.label == "New thread"));
    }

    #[test]
    fn file_results_keep_their_paths_beyond_the_display_limit() {
        let files: Vec<_> = (0..200)
            .map(|i| super::file_entry(std::path::Path::new(&format!("src/module-{i}.rs"))))
            .collect();
        assert_eq!(ranked(&files, "module").len(), super::MAX_RESULTS);
        let hit = ranked(&files, "mod199rs")[0];
        assert!(
            matches!(&files[hit].target, Target::File(path) if path == std::path::Path::new("src/module-199.rs"))
        );
    }

    #[test]
    fn threads_keep_indices_across_deletions_and_archives() {
        let mut space = helm_core::navigation::Workspace::new("Work".into());
        space.open_project("/app".into());
        space.create_thread(0, "Removed");
        space.create_thread(0, "First");
        space.create_thread(0, "Second");
        space.projects[0].remove(0);
        space.projects[0].archive(1, true);
        let entries = locations(&[space]);
        assert_eq!(entries.len(), 4);
        let archived = &entries[ranked(&entries, "First")[0]];
        assert!(archived.label.starts_with("Archived"));
        assert!(matches!(archived.target, Target::Thread((0, 0, 1))));
        assert!(matches!(
            entries[ranked(&entries, "Second")[0]].target,
            Target::Thread((0, 0, 2))
        ));
    }

    #[test]
    fn identical_project_names_keep_distinct_destinations() {
        let mut first = helm_core::navigation::Workspace::new("Personal".into());
        let mut second = helm_core::navigation::Workspace::new("Work".into());
        first.open_project("/local/app".into());
        second.open_project("/office/app".into());
        let entries = locations(&[first, second]);
        assert!(matches!(
            entries[ranked(&entries, "office/app")[0]].target,
            Target::Location(1, Some(0))
        ));
        assert!(matches!(
            entries[ranked(&entries, "Workspace · Personal")[0]].target,
            Target::Location(0, None)
        ));
    }
    #[test]
    fn fuzzy_search_preserves_order_and_maps_to_original_commands() {
        let entries = commands(true, true);
        assert_eq!(
            ranked(&entries, " "),
            (0..entries.len()).collect::<Vec<_>>()
        );
        assert_eq!(
            entries[ranked(&entries, " OpStg ")[0]].label,
            "Open settings"
        );
        assert!(score("settings", "set").unwrap() < score("reset", "set").unwrap());
        assert!(score("café menu", "féu").is_some());
        assert!(ranked(&entries, "zzzz").is_empty());
    }

    #[test]
    fn palette_limits_commands_to_the_current_context() {
        let available = |project, thread| {
            commands(project, thread)
                .into_iter()
                .map(|entry| entry.label)
                .collect::<Vec<_>>()
        };
        let empty = available(false, false);
        assert!(empty.contains(&"Add project".into()));
        assert!(!empty.contains(&"New thread".into()));
        let project = available(true, false);
        assert!(project.contains(&"New thread".into()));
        assert!(!project.contains(&"Rename thread".into()));
        assert!(available(true, true).contains(&"Rename thread".into()));
    }
}
