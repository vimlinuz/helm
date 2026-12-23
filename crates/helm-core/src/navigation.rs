//! Persisted navigation. Indices are stable while collections are append-only.
use std::{path::PathBuf, time::SystemTime};

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Running,
    Waiting,
    Completed,
    Failed,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Thread {
    #[serde(default)]
    pub usage: Option<crate::provider::Usage>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
    pub draft: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub provider: crate::ProviderKind,
    pub entries: Vec<crate::Entry>,
    pub title: String,
    pub activity: Activity,
    pub updated: SystemTime,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Project {
    pub path: PathBuf,
    pub threads: Vec<Thread>,
    pub active_thread: Option<usize>,
}

impl Project {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Workspace {
    pub name: String,
    pub projects: Vec<Project>,
    pub active_project: Option<usize>,
}

impl Workspace {
    pub fn new(name: String) -> Self {
        Self {
            name,
            projects: Vec::new(),
            active_project: None,
        }
    }

    pub fn project(&self) -> Option<&Project> {
        self.projects.get(self.active_project?)
    }

    pub fn thread(&self) -> Option<&Thread> {
        let project = self.project()?;
        project.threads.get(project.active_thread?)
    }

    /// The caller resolves symlinks and validates the directory off the UI thread.
    pub fn open_project(&mut self, path: PathBuf) -> usize {
        let index = self
            .projects
            .iter()
            .position(|p| p.path == path)
            .unwrap_or_else(|| {
                self.projects.push(Project {
                    path,
                    threads: vec![],
                    active_thread: None,
                });
                self.projects.len() - 1
            });
        self.active_project = Some(index);
        index
    }

    pub fn create_thread(&mut self, project: usize, title: &str) {
        let p = &mut self.projects[project];
        let title = title.trim();
        p.active_thread = Some(p.threads.len());
        p.threads.push(Thread {
            usage: None,
            model: String::new(),
            effort: None,
            draft: String::new(),
            session_id: None,
            provider: crate::ProviderKind::Codex,
            entries: Vec::new(),
            title: if title.is_empty() {
                format!("New thread {}", p.threads.len() + 1)
            } else {
                title.into()
            },
            activity: Activity::Idle,
            updated: SystemTime::now(),
        });
        self.active_project = Some(project);
    }

    pub fn select(&mut self, project: usize, thread: usize) {
        self.active_project = Some(project);
        self.projects[project].active_thread = Some(thread);
    }

    pub fn matches(&self, query: &str) -> Vec<(usize, Vec<usize>)> {
        let query = query.trim().to_lowercase();
        self.projects
            .iter()
            .enumerate()
            .filter_map(|(i, project)| {
                let all = query.is_empty() || project.name().to_lowercase().contains(&query);
                let hits: Vec<_> = project
                    .threads
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, thread)| all || thread.title.to_lowercase().contains(&query))
                    .map(|(j, _)| j)
                    .collect();
                (all || !hits.is_empty()).then_some((i, hits))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_a_directory_restores_its_selected_thread() {
        let mut ws = Workspace::new("Local".into());
        let first = ws.open_project("/a/repo".into());
        ws.create_thread(first, "One");
        ws.create_thread(first, "Two");
        ws.select(first, 0);
        ws.open_project("/b/repo".into());
        assert!(ws.thread().is_none());
        assert_eq!(ws.open_project("/a/repo".into()), first);
        assert_eq!(ws.projects.len(), 2);
        assert_eq!(ws.thread().unwrap().title, "One");
    }

    #[test]
    fn thread_history_stays_with_its_project() {
        let mut ws = Workspace::new("Local".into());
        let first = ws.open_project("/a".into());
        ws.create_thread(first, "Fix tests");
        let prompt = crate::Entry::User {
            detail: "10:28".into(),
            text: "Run tests".into(),
        };
        ws.projects[first].threads[0].entries.push(prompt.clone());
        let second = ws.open_project("/b".into());
        ws.create_thread(second, "Fix tests");
        assert!(ws.thread().unwrap().entries.is_empty());
        ws.select(first, 0);
        assert_eq!(ws.thread().unwrap().entries, [prompt]);
    }

    #[test]
    fn search_preserves_indices_and_selection() {
        let mut ws = Workspace::new("Local".into());
        ws.open_project("/alpha".into());
        let p = ws.open_project("/beta".into());
        ws.create_thread(p, " Fix Tests ");
        ws.create_thread(p, " ");
        assert_eq!(ws.matches(" TEST "), vec![(p, vec![0])]);
        assert_eq!(ws.matches("Beta"), vec![(p, vec![1, 0])]);
        assert_eq!(ws.thread().unwrap().title, "New thread 2");
        assert!(ws.matches("absent").is_empty());
    }
}

impl Thread {
    /// Restore text for review without overwriting edits or dispatching a turn.
    pub fn recover_prompt(&mut self) -> Option<String> {
        if self.activity != Activity::Failed || !self.draft.is_empty() {
            return None;
        }
        let text = self.entries.iter().rev().find_map(|entry| match entry {
            crate::Entry::User { text, .. } => Some(text.clone()),
            _ => None,
        })?;
        self.draft.clone_from(&text);
        Some(text)
    }
}

#[test]
fn recovery_preserves_newer_drafts_and_never_dispatches() {
    let mut workspace = Workspace::new("test".into());
    workspace.open_project("/tmp".into());
    workspace.create_thread(0, "test");
    let thread = &mut workspace.projects[0].threads[0];
    thread.entries.push(crate::Entry::User {
        detail: String::new(),
        text: "edit".into(),
    });
    thread.activity = Activity::Failed;
    thread.draft = "more recent".into();
    assert_eq!(thread.recover_prompt(), None);
    assert_eq!(thread.draft, "more recent");
    thread.draft.clear();
    assert_eq!(thread.recover_prompt().as_deref(), Some("edit"));
    assert_eq!(thread.activity, Activity::Failed);
}
