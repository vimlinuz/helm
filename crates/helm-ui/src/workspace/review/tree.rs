use super::*;
use gpui_kit::assets::IconName as Glyph;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

#[derive(Default)]
pub(super) struct Directory {
    folders: BTreeMap<PathBuf, Directory>,
    files: Vec<usize>,
}

impl Directory {
    pub(super) fn index(files: &[PathBuf]) -> Self {
        let mut root = Self::default();
        for (i, path) in files.iter().enumerate() {
            let mut parent = &mut root;
            for part in path.parent().into_iter().flatten() {
                parent = parent.folders.entry(part.into()).or_default();
            }
            parent.files.push(i);
        }
        root
    }

    fn rows(&self, path: &Path, expanded: &HashSet<PathBuf>, rows: &mut Vec<Row>) {
        for (name, child) in &self.folders {
            let next = path.join(name);
            rows.push(Row::Folder(next.clone()));
            if expanded.contains(&next) {
                child.rows(&next, expanded, rows);
            }
        }
        rows.extend(self.files.iter().copied().map(Row::File));
    }
}

#[derive(Debug, PartialEq)]
enum Row {
    Folder(PathBuf),
    File(usize),
}

#[derive(Default)]
pub(super) struct Tree {
    root: Directory,
    expanded: HashSet<PathBuf>,
    collapsed_root: bool,
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
}

impl Tree {
    pub(super) fn replace(&mut self, root: Directory) {
        self.root = root;
    }

    pub(super) fn rebuild(&mut self, files: &[PathBuf], query: &str) {
        self.rows.clear();
        if query.is_empty() {
            self.rows.push(Row::Folder(PathBuf::new()));
            if !self.collapsed_root {
                self.root
                    .rows(Path::new(""), &self.expanded, &mut self.rows);
            }
        } else {
            let query = query.to_lowercase();
            self.rows.extend(
                files
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.to_string_lossy().to_lowercase().contains(&query))
                    .map(|(i, _)| Row::File(i)),
            );
        }
    }

    fn toggle(&mut self, path: &Path) {
        if path.as_os_str().is_empty() {
            self.collapsed_root = !self.collapsed_root;
        } else if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
    }

    pub(super) fn reset_scroll(&self) {
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }
}

impl Review {
    pub(super) fn rebuild_tree(&mut self, cx: &App) {
        if let Some(repo) = &self.repo {
            self.tree
                .rebuild(&repo.files, &self.filter.read(cx).value());
        }
    }

    pub(super) fn browser(&self, cx: &Context<Self>) -> Div {
        let rows = self.tree.rows.len();
        let mut pane = v_flex().size_full().min_h_0().child(
            div()
                .p(theme::ROW_INSET)
                .flex_shrink_0()
                .child(Input::new(&self.filter)),
        );
        if rows == 0 {
            return pane.child(theme::empty_state("No matching files", cx));
        }
        pane = pane.child(
            uniform_list(
                "file-tree",
                rows,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| this.tree_row(i, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.tree.scroll)
            .flex_1()
            .min_h_0()
            .w_full(),
        );
        pane
    }

    fn tree_row(&self, row: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let repo = self.repo.as_ref()?;
        let colors = &cx.theme().colors;
        let (path, index) = match self.tree.rows.get(row)? {
            Row::Folder(path) => (path, None),
            Row::File(i) => (repo.files.get(*i)?, Some(*i)),
        };
        let root = path.as_os_str().is_empty();
        let open = if root {
            !self.tree.collapsed_root
        } else {
            self.tree.expanded.contains(path)
        };
        let display = if root { &repo.root } else { path };
        let searching = !self.filter.read(cx).value().is_empty();
        let label = if searching {
            display.display().to_string()
        } else {
            display
                .file_name()
                .unwrap_or(display.as_os_str())
                .to_string_lossy()
                .into_owned()
        };
        let depth = if searching {
            0
        } else {
            path.components().count()
        };
        let selected = index.is_some() && index == self.selected;
        let target = path.clone();
        let icon = if index.is_some() {
            Glyph::File
        } else if open {
            Glyph::FolderOpen
        } else {
            Glyph::Folder
        };
        let content = h_flex()
            .w_full()
            .min_w_0()
            .gap(theme::CONTROL_GAP)
            .pl(px(12. * depth.min(12) as f32))
            .when(index.is_none(), |d| {
                d.child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(12.)),
                )
            })
            .child(
                Icon::new(icon)
                    .size(px(15.))
                    .text_color(if index.is_none() {
                        colors.primary
                    } else {
                        colors.muted_foreground
                    }),
            )
            .child(div().flex_1().min_w_0().truncate().child(label));
        Some(
            Button::new(("tree-entry", row))
                .compact()
                .ghost()
                .w_full()
                .h(px(26.))
                .when(selected, |b| {
                    b.bg(theme::row_selected(cx))
                        .border_1()
                        .border_color(colors.border.opacity(0.7))
                        .font_weight(FontWeight::MEDIUM)
                })
                .child(content)
                .tooltip(display.display().to_string())
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if index.is_some() {
                        this.select(index, cx);
                    } else {
                        this.tree.toggle(&target);
                        this.rebuild_tree(cx);
                        cx.notify();
                    }
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Directory, Path, Row, Tree};
    #[test]
    fn nested_folders_and_search_preserve_original_file_indices() {
        let files = ["README", "src/a.rs", "src/lib/b.rs", "tests/a.rs"].map(Into::into);
        let mut tree = Tree::default();
        tree.replace(Directory::index(&files));
        tree.rebuild(&files, "");
        assert_eq!(
            tree.rows,
            [
                Row::Folder("".into()),
                Row::Folder("src".into()),
                Row::Folder("tests".into()),
                Row::File(0)
            ]
        );
        for name in ["src", "src/lib"] {
            tree.toggle(Path::new(name));
        }
        tree.rebuild(&files, "");
        assert_eq!(tree.rows[3], Row::File(2));
        tree.toggle(Path::new("src"));
        tree.rebuild(&files, "");
        assert!(!tree.rows.contains(&Row::File(2)));
        tree.rebuild(&files, "A.RS");
        assert_eq!(tree.rows, [Row::File(1), Row::File(3)]);
        tree.toggle(Path::new(""));
        tree.rebuild(&files, "");
        assert_eq!(tree.rows.len(), 1);
    }
}
