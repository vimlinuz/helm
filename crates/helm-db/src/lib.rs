//! SQLite persistence for the local desktop session.
use helm_core::{Session, SessionStore};
use rusqlite::{Connection, OptionalExtension};
use std::{
    error::Error,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Pending {
    snapshot: Option<Session>,
    receipts: Vec<tokio::sync::oneshot::Sender<bool>>,
}

pub struct Store {
    pending: Arc<Mutex<Pending>>,
    wake: Option<SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}

impl Store {
    pub fn open(path: &Path) -> Result<(Session, Self)> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => conn.execute_batch(
                "BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS session (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    revision INTEGER NOT NULL, state TEXT NOT NULL
                );
                PRAGMA user_version = 1;
                COMMIT;",
            )?,
            1 => (),
            _ => return Err("Unsupported Helm database version".into()),
        }
        let row = conn
            .query_row("SELECT revision, state FROM session WHERE id=1", [], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?;
        let (mut revision, mut session) = match row {
            Some((revision, data)) => (revision, serde_json::from_str::<Session>(&data)?),
            None => (0, Session::default()),
        };
        if session.active >= session.spaces.len()
            || session.spaces.iter().any(|w| {
                w.active_project.is_some_and(|i| i >= w.projects.len())
                    || w.projects
                        .iter()
                        .any(|p| p.active_thread.is_some_and(|i| i >= p.threads.len()))
            })
        {
            return Err("Invalid selections in saved session".into());
        }
        for thread in session
            .spaces
            .iter_mut()
            .flat_map(|w| &mut w.projects)
            .flat_map(|p| &mut p.threads)
        {
            use helm_core::navigation::Activity;
            if matches!(thread.activity, Activity::Running | Activity::Waiting) {
                thread.activity = Activity::Failed;
                thread.entries.push(helm_core::Entry::Assistant {
                    detail: "Interrupted".into(),
                    markdown: "Helm closed before the result was saved. Check the project before retrying. No request was replayed.".into(),
                });
            }
        }
        let pending = Arc::new(Mutex::new(Pending::default()));
        let latest = pending.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let error = failed.clone();
        let (wake, rx) = sync_channel(1);
        let worker = thread::Builder::new()
            .name("helm-session".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    // Coalesce edits, but flush immediately when the window closes.
                    let _ = rx.recv_timeout(Duration::from_millis(90));
                    let Pending { snapshot, receipts } =
                        std::mem::take(&mut *latest.lock().unwrap());
                    let Some(snapshot) = snapshot else {
                        continue;
                    };
                    match write(&conn, revision, &snapshot) {
                        Ok(()) => {
                            revision += 1;
                            error.store(false, Ordering::Release);
                        }
                        Err(e) => {
                            eprintln!("Unable to save Helm session: {e}");
                            error.store(true, Ordering::Release);
                        }
                    }
                    for receipt in receipts {
                        let _ = receipt.send(!error.load(Ordering::Acquire));
                    }
                }
            })?;
        Ok((
            session,
            Self {
                pending,
                wake: Some(wake),
                worker: Some(worker),
                failed,
            },
        ))
    }
}

// A single SQLite statement commits navigation, history and drafts together.
// A stale second instance must never replace a newer snapshot.
fn write(conn: &Connection, revision: i64, session: &Session) -> Result<()> {
    let json = serde_json::to_string(session)?;
    let changed = if revision == 0 {
        conn.execute("INSERT OR IGNORE INTO session VALUES (1,1,?1)", [json])?
    } else {
        conn.execute(
            "UPDATE session SET state=?1,revision=revision+1 WHERE id=1 AND revision=?2",
            rusqlite::params![json, revision],
        )?
    };
    if changed != 1 {
        return Err("Another Helm window updated this session".into());
    }
    Ok(())
}

impl SessionStore for Store {
    fn save(&self, session: Session) {
        self.pending.lock().unwrap().snapshot = Some(session);
        let _ = self.wake.as_ref().unwrap().try_send(());
    }
    fn checkpoint(&self, session: Session) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let mut pending = self.pending.lock().unwrap();
        pending.snapshot = Some(session);
        pending.receipts.push(tx);
        drop(pending);
        let _ = self.wake.as_ref().unwrap().try_send(());
        rx
    }
    fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helm_core::{Entry, ProviderKind, navigation::Workspace};

    #[test]
    fn big_pickle_defaults_only_when_no_preference_was_saved() -> Result<()> {
        let mut session = Session::default();
        assert_eq!(session.opencode_model, "opencode/big-pickle");
        let ws = &mut session.spaces[0];
        ws.open_project("/test".into());
        ws.create_thread(0, "Existing");
        let thread = &mut ws.projects[0].threads[0];
        thread.provider = ProviderKind::OpenCode;
        thread.model = "fixture/existing".into();

        let mut legacy = serde_json::to_value(&session)?;
        legacy.as_object_mut().unwrap().remove("opencode_model");
        legacy.as_object_mut().unwrap().remove("picker");
        let restored: Session = serde_json::from_value(legacy)?;
        assert_eq!(restored.opencode_model, "opencode/big-pickle");
        assert_eq!(
            restored.spaces[0].thread().unwrap().model,
            "fixture/existing"
        );

        session.opencode_model.clear();
        let restored: Session = serde_json::from_value(serde_json::to_value(session)?)?;
        assert!(restored.opencode_model.is_empty());
        Ok(())
    }

    #[test]
    fn restart_restores_last_draft_history_and_selection() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("helm-session-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let path = dir.join("test.db");
        let (mut session, store) = Store::open(&path)?;
        let (stale, other) = Store::open(&path)?;
        session.spaces.push(Workspace::new("Work".into()));
        session.active = 1;
        session.light = true;
        session.font_delta = 3;
        session.zoom_steps = 2;
        session.opencode_model = "fixture/new".into();
        session
            .picker
            .favorites
            .push((ProviderKind::OpenCode, "fixture/new".into()));
        session.picker.recent.push((
            ProviderKind::Codex,
            "abc".into(),
            std::time::SystemTime::now(),
        ));
        session.picker.remember = true;
        let ws = &mut session.spaces[1];
        ws.open_project("/test".into());
        ws.create_thread(0, "First");
        ws.create_thread(0, "Second");
        ws.select(0, 0);
        let t = &mut ws.projects[0].threads[0];
        let id = t.id.clone();
        t.pinned = true;
        t.unread = true;
        t.provider = ProviderKind::OpenCode;
        t.model = "mock/test".into();
        t.effort = Some("high".into());
        t.session_id = Some("session-1".into());
        t.attachments.push("/tmp/test.md".into());
        t.queue.push(helm_core::navigation::QueuedPrompt {
            text: "next".into(),
            model: "fixture".into(),
            effort: None,
            read_only: true,
            files: vec!["image.png".into()],
        });
        t.activity = helm_core::navigation::Activity::Running;
        t.entries.push(Entry::User {
            tokens: Some(helm_core::provider::TurnTokens {
                input: 53,
                cost_microusd: Some(25000),
                output: 12,
            }),
            detail: String::new(),
            text: "hello".into(),
        });
        t.bookmarks.insert(0);
        for i in 0..40 {
            session.spaces[1].projects[0].threads[0].draft = format!("draft {i}\nλ");
            store.save(session.clone());
        }
        assert!(store.checkpoint(session).blocking_recv()?);
        drop(store);
        assert!(!other.checkpoint(stale).blocking_recv()?);
        drop(other);
        let (restored, store) = Store::open(&path)?;
        assert!(restored.light);
        assert!(
            restored.spaces[restored.active]
                .recent_projects()
                .next()
                .is_some()
        );
        assert_eq!(restored.font_delta, 3);
        assert_eq!(restored.zoom_steps, 2);
        assert_eq!(restored.opencode_model, "fixture/new");
        assert_eq!(restored.picker.favorites[0].1, "fixture/new");
        assert_eq!(restored.picker.recent[0].1, "abc");
        assert!(restored.picker.remember);
        let thread = restored.spaces[restored.active].thread().unwrap();
        assert_eq!(thread.id, id);
        assert_eq!(thread.bookmarks, [0].into());
        assert!(
            matches!(thread.entries[0], Entry::User {tokens: Some(t),..} if t.input==53 && t.output==12 && t.cost_microusd==Some(25000))
        );
        assert_eq!(thread.attachments[0], std::path::Path::new("/tmp/test.md"));
        assert_eq!(thread.queue[0].text, "next");
        assert!(thread.queue[0].read_only);
        assert!(thread.pinned && thread.unread);
        assert_eq!(thread.draft, "draft 39\nλ");
        assert_eq!(thread.provider, ProviderKind::OpenCode);
        assert_eq!(thread.entries.len(), 2);
        assert_eq!(thread.model, "mock/test");
        assert_eq!(thread.effort.as_deref(), Some("high"));
        assert_eq!(thread.session_id.as_deref(), Some("session-1"));
        assert_eq!(thread.activity, helm_core::navigation::Activity::Failed);
        drop(store);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
