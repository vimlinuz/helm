use super::*;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use std::rc::Rc;

type Entry = (&'static str, Box<dyn Action>);

fn commands(has_project: bool, has_thread: bool) -> Vec<Entry> {
    let mut items: Vec<Entry> = vec![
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
        w.open_dialog(cx, move |dialog, _, _| {
            let focus = focus.clone();
            let commands = entries.clone();
            // Dispatch on the workspace after dismissal. The dialog owns keyboard focus.
            let list = Command::new(&state)
                .placeholder("Search commands")
                .max_h(px(320.))
                .items(
                    entries
                        .iter()
                        .map(|(label, _)| CommandItem::new().label(*label)),
                )
                .on_confirm(move |index, w, cx| {
                    w.close_dialog(cx);
                    focus.dispatch_action(commands[index.row].1.as_ref(), w, cx);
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
    use super::commands;
    #[test]
    fn palette_limits_commands_to_the_current_context() {
        let available = |project, thread| {
            commands(project, thread)
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        };
        let empty = available(false, false);
        assert!(empty.contains(&"Add project"));
        assert!(!empty.contains(&"New thread"));
        let project = available(true, false);
        assert!(project.contains(&"New thread"));
        assert!(!project.contains(&"Rename thread"));
        assert!(available(true, true).contains(&"Rename thread"));
    }
}
