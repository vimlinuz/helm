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

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub text: String,
    pub files: Vec<PathBuf>,
    pub model: String,
    pub effort: Option<String>,
    #[serde(rename = "read_only")]
    pub permissions: crate::provider::PermissionMode,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Thread {
    /// Entries are append-only for the lifetime of the thread.
    #[serde(default)]
    pub bookmarks: std::collections::BTreeSet<usize>,
    #[serde(default)]
    pub attachments: Vec<PathBuf>,
    #[serde(default)]
    pub queue: Vec<QueuedPrompt>,
    #[serde(default)]
    #[serde(rename = "read_only")]
    pub permissions: crate::provider::PermissionMode,
    #[serde(default)]
    pub history_start: usize,
    #[serde(default = "new_thread_id")]
    pub id: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub unread: bool,
    // Vacant indices stay reserved until the next launch.
    #[serde(skip)]
    pub removed: bool,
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

fn new_thread_id() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("Linux random source");
    format!("{:032x}", u128::from_le_bytes(bytes))
}

impl Project {
    pub fn unread_count(&self) -> usize {
        self.threads
            .iter()
            .filter(|t| t.unread && !t.archived && !t.removed)
            .count()
    }

    pub fn archive(&mut self, i: usize, archived: bool) {
        self.threads[i].archived = archived;
        if archived && self.active_thread == Some(i) {
            self.active_thread = self.threads.iter().rposition(|t| !t.removed && !t.archived);
        }
    }

    pub fn remove(&mut self, i: usize) {
        self.archive(i, true);
        let t = &mut self.threads[i];
        t.removed = true;
        t.entries = Vec::new();
        t.bookmarks.clear();
        t.draft = String::new();
        t.queue.clear();
        t.attachments.clear();
        t.session_id = None;
        t.title = String::new();
    }

    /// Only compact an owned snapshot. Live UI callbacks use the original indices.
    pub fn compact_snapshot(&mut self) {
        if let Some(i) = self.active_thread {
            self.active_thread = Some(self.threads[..i].iter().filter(|t| !t.removed).count());
        }
        self.threads.retain(|t| !t.removed);
    }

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
    #[serde(default)]
    recent_projects: Vec<usize>,
}

impl Workspace {
    pub fn new(name: String) -> Self {
        Self {
            name,
            projects: Vec::new(),
            active_project: None,
            recent_projects: vec![],
        }
    }

    pub fn activate_project(&mut self, index: usize) {
        self.active_project = Some(index);
        self.recent_projects.retain(|&p| p != index);
        self.recent_projects.insert(0, index);
        self.recent_projects.truncate(5);
    }

    pub fn recent_projects(&self) -> impl Iterator<Item = &Project> {
        self.recent_projects
            .iter()
            .copied()
            .chain(
                self.active_project
                    .filter(|_| self.recent_projects.is_empty()),
            )
            .filter_map(|i| self.projects.get(i))
            .take(5)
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
        self.activate_project(index);
        index
    }

    pub fn create_thread(&mut self, project: usize, title: &str) {
        let p = &mut self.projects[project];
        let title = title.trim();
        p.active_thread = Some(p.threads.len());
        p.threads.push(Thread {
            bookmarks: Default::default(),
            id: new_thread_id(),
            pinned: false,
            archived: false,
            unread: false,
            removed: false,
            usage: None,
            model: String::new(),
            effort: None,
            attachments: vec![],
            queue: vec![],
            permissions: Default::default(),
            history_start: 0,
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
        self.activate_project(project);
    }

    pub fn select(&mut self, project: usize, thread: usize) {
        self.activate_project(project);
        self.projects[project].active_thread = Some(thread);
        self.projects[project].threads[thread].unread = false;
    }

    pub fn matches(&self, query: &str) -> Vec<(usize, Vec<usize>)> {
        let query = query.trim().to_lowercase();
        self.projects
            .iter()
            .enumerate()
            .filter_map(|(i, project)| {
                let all = query.is_empty() || project.name().to_lowercase().contains(&query);
                let mut hits: Vec<_> = project
                    .threads
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, thread)| {
                        !thread.removed && (all || thread.title.to_lowercase().contains(&query))
                    })
                    .map(|(j, _)| j)
                    .collect();
                hits.sort_by_key(|&i| {
                    let t = &project.threads[i];
                    (t.archived, !t.pinned)
                });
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
            tokens: None,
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
    /// Never upgrade an already queued prompt when changing the composer.
    pub fn set_permissions(&mut self, mode: crate::provider::PermissionMode) {
        use crate::provider::PermissionMode;
        if self.permissions == mode {
            return;
        }
        self.permissions = mode;
        for item in &mut self.queue {
            item.permissions = if mode == PermissionMode::ReadOnly {
                PermissionMode::ReadOnly
            } else {
                item.permissions.for_new_session()
            };
        }
    }

    /// A local copy has its own provider session from the first send.
    pub fn fork(&self, title: String, count: usize) -> Self {
        Self {
            id: new_thread_id(),
            title,
            attachments: vec![],
            queue: vec![],
            permissions: self.permissions.for_new_session(),
            bookmarks: self
                .bookmarks
                .range(..count.min(self.entries.len()))
                .copied()
                .collect(),
            history_start: self.history_start.min(count),
            entries: self.entries.iter().take(count).cloned().collect(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            provider: self.provider,
            activity: Activity::Idle,
            updated: SystemTime::now(),
            draft: String::new(),
            pinned: false,
            archived: false,
            unread: false,
            removed: false,
            session_id: None,
            usage: None,
        }
    }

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
        tokens: None,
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

#[test]
fn pin_archive_and_delete_preserve_live_keys_and_snapshot_selection() {
    let mut ws = Workspace::new("Local".into());
    let p = ws.open_project("/repo".into());
    for title in ["First", "Second", "Third"] {
        ws.create_thread(p, title);
    }
    ws.projects[p].threads[0].pinned = true;
    ws.projects[p].archive(1, true);
    assert_eq!(ws.matches(""), [(p, vec![0, 2, 1])]);
    ws.projects[p].remove(0);
    assert_eq!(ws.matches(""), [(p, vec![2, 1])]);
    let id = ws.thread().unwrap().id.clone();
    let mut snapshot = ws.clone();
    snapshot.projects[p].compact_snapshot();
    assert_eq!(snapshot.projects[p].active_thread, Some(1));
    assert_eq!(snapshot.thread().unwrap().id, id);
    assert_eq!(ws.projects[p].active_thread, Some(2));
    ws.projects[p].archive(2, true);
    assert!(ws.thread().is_none());
    ws.projects[p].archive(1, false);
    ws.select(p, 1);
    assert_eq!(ws.thread().unwrap().title, "Second");
}

#[test]
fn fork_has_independent_identity_and_session() {
    let mut ws = Workspace::new("Local".into());
    let p = ws.open_project("/repo".into());
    ws.create_thread(p, "Source");
    let source = &mut ws.projects[p].threads[0];
    source.session_id = Some("local-provider".into());
    source.permissions = crate::provider::PermissionMode::FullAccess;
    source.draft = "private draft".into();
    source.entries = vec![
        crate::Entry::User {
            tokens: None,
            detail: String::new(),
            text: "hello".into()
        };
        2
    ];
    source.bookmarks.extend([0, 1]);
    let fork = source.fork("Fork".into(), 1);
    assert_eq!(fork.permissions, crate::provider::PermissionMode::Ask);
    assert_ne!(source.id, fork.id);
    assert_eq!(fork.bookmarks, [0].into());
    assert_eq!(source.bookmarks.len(), 2);
    assert_eq!(source.entries.len(), 2);
    assert_eq!(fork.entries, source.entries[..1]);
    assert!(fork.session_id.is_none() && fork.draft.is_empty());
}

#[test]
fn changing_permissions_revokes_unattended_queue_access_without_upgrading_prompts() {
    use crate::provider::PermissionMode::*;
    let mut ws = Workspace::new("Local".into());
    let p = ws.open_project("/repo".into());
    ws.create_thread(p, "First");
    let t = &mut ws.projects[p].threads[0];
    assert_eq!(t.permissions, Ask);
    t.set_permissions(FullAccess);
    for permissions in [ReadOnly, Ask, FullAccess] {
        t.queue.push(QueuedPrompt {
            text: "test".into(),
            files: vec![],
            model: String::new(),
            effort: None,
            permissions,
        });
    }
    t.set_permissions(Auto);
    assert_eq!(
        t.queue.iter().map(|q| q.permissions).collect::<Vec<_>>(),
        [ReadOnly, Ask, Ask]
    );
    t.set_permissions(ReadOnly);
    t.set_permissions(FullAccess);
    assert!(t.queue.iter().all(|q| q.permissions == ReadOnly));
}

#[test]
fn unread_count_follows_visibility_and_selection() {
    let mut ws = Workspace::new("Local".into());
    let p = ws.open_project("/repo".into());
    for title in ["First", "Second", "Third"] {
        ws.create_thread(p, title);
        ws.projects[p].threads.last_mut().unwrap().unread = true;
    }
    assert_eq!(ws.projects[p].unread_count(), 3);
    ws.projects[p].archive(1, true);
    ws.projects[p].remove(2);
    assert_eq!(ws.projects[p].unread_count(), 1);
    ws.select(p, 0);
    assert_eq!(ws.projects[p].unread_count(), 0);
}

#[test]
fn recent_projects_are_unique_and_follow_thread_navigation() {
    let mut ws = Workspace::new("Local".into());
    for i in 0..7 {
        let p = ws.open_project(format!("/repo/{i}").into());
        ws.create_thread(p, "thread");
    }
    ws.select(3, 0);
    ws.open_project("/repo/6".into());
    assert_eq!(
        ws.recent_projects().map(Project::name).collect::<Vec<_>>(),
        ["6", "3", "5", "4", "2"]
    );
}
