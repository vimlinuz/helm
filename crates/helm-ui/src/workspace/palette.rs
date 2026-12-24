use super::*;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use std::{cell::RefCell, rc::Rc};

struct Entry {
    label: String,
    search: String,
    target: Target,
}

enum Target {
    Command(Box<dyn Action>),
}

impl Entry {
    fn new(label: String, target: Target) -> Self {
        Self {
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

fn ranked(entries: &[Entry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let mut hits: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, entry)| score(&entry.search, &query).map(|score| (score, i)))
        .collect();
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
        items.push(("Open project in external editor", Box::new(OpenEditor)));
        items.push(("Manage worktrees", Box::new(ProjectTrees)));
        items.push(("Toggle terminal", Box::new(ToggleTerminal)));
    }
    if has_thread {
        items.insert(1, ("Choose provider and model", Box::new(PickModel)));
        items.push(("Find in conversation", Box::new(FindConversation)));
        items.push(("Rename thread", Box::new(RenameThread)));
    }
    items
        .into_iter()
        .map(|(label, action)| Entry::new(label.into(), Target::Command(action)))
        .collect()
}

impl Workspace {
    pub(super) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if w.has_active_dialog(cx) {
            return;
        }
        self.picker = None;
        let entries = Rc::new(commands(
            self.nav.current().project().is_some(),
            self.nav.selected_thread().is_some(),
        ));
        let state = cx.new(|cx| CommandState::new(w, cx));
        let input = state.clone();
        let focus = self.focus.clone();
        let results = Rc::new(RefCell::new(Rc::new(ranked(&entries, ""))));
        w.open_dialog(cx, move |dialog, _, _| {
            let visible = results.borrow().clone();
            let results = results.clone();
            let source = entries.clone();
            let focus = focus.clone();
            let commands = entries.clone();
            // Dispatch on the workspace after dismissal. The dialog owns keyboard focus.
            let list = Command::new(&state)
                .placeholder("Search commands")
                .max_h(px(320.))
                .filterable(false)
                .on_query(move |query, w, _| {
                    *results.borrow_mut() = Rc::new(ranked(&source, query));
                    w.refresh();
                })
                .items(
                    visible
                        .iter()
                        .map(|&i| CommandItem::new().label(entries[i].label.clone())),
                )
                .on_confirm(move |index, w, cx| {
                    let Some(&i) = visible.get(index.row) else {
                        return;
                    };
                    w.close_dialog(cx);
                    match &commands[i].target {
                        Target::Command(action) => focus.dispatch_action(action.as_ref(), w, cx),
                    }
                });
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
    use super::{commands, ranked, score};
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
