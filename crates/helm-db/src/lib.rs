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

pub struct Store {
    pending: Arc<Mutex<Option<Session>>>,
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
        let (mut revision, session) = match row {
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
        let pending = Arc::new(Mutex::new(None));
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
                    let Some(snapshot) = latest.lock().unwrap().take() else {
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
        *self.pending.lock().unwrap() = Some(session);
        let _ = self.wake.as_ref().unwrap().try_send(());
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
    fn restart_restores_last_draft_history_and_selection() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("helm-session-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let path = dir.join("test.db");
        let (mut session, store) = Store::open(&path)?;
        let (stale, other) = Store::open(&path)?;
        session.spaces.push(Workspace::new("Work".into()));
        session.active = 1;
        let ws = &mut session.spaces[1];
        ws.open_project("/test".into());
        ws.create_thread(0, "First");
        ws.create_thread(0, "Second");
        ws.select(0, 0);
        let t = &mut ws.projects[0].threads[0];
        t.provider = ProviderKind::OpenCode;
        t.entries.push(Entry::User {
            detail: String::new(),
            text: "hello".into(),
        });
        for i in 0..40 {
            session.spaces[1].projects[0].threads[0].draft = format!("draft {i}\nλ");
            store.save(session.clone());
        }
        drop(store);
        other.save(stale);
        drop(other);
        let (restored, store) = Store::open(&path)?;
        let thread = restored.spaces[restored.active].thread().unwrap();
        assert_eq!(thread.draft, "draft 39\nλ");
        assert_eq!(thread.provider, ProviderKind::OpenCode);
        assert_eq!(thread.entries.len(), 1);
        drop(store);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
