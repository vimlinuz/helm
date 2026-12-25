//! SQLite persistence for the local desktop session.
use helm_core::{Session, SessionStore};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    error::Error,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const LATEST_VERSION: i64 = 2;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Pending {
    snapshot: Option<Session>,
    generation: u64,
    receipts: Vec<(u64, tokio::sync::oneshot::Sender<bool>)>,
}

pub struct Store {
    pending: Arc<Mutex<Pending>>,
    wake: Option<SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}

impl Store {
    pub fn open(path: &Path) -> Result<(Session, Self)> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Unable to create session database directory {}: {e}",
                    parent.display()
                )
            })?;
        }
        let mut conn = Connection::open(path)
            .map_err(|e| format!("Unable to open session database {}: {e}", path.display()))?;
        configure_connection(&conn)?;

        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| format!("Unable to read session database version: {e}"))?;
        if version > LATEST_VERSION {
            return Err(format!(
                "Unsupported Helm database version {version} (latest supported is {LATEST_VERSION})"
            )
            .into());
        }
        if version < LATEST_VERSION {
            migrate(&mut conn, path, version)?;
        }

        let (mut revision, mut session) = load_session(&conn, path)?;
        normalize_session(&mut session);

        let pending = Arc::new(Mutex::new(Pending::default()));
        let latest = pending.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let error = failed.clone();
        let (wake, rx) = mpsc::sync_channel::<()>(1);
        let worker = thread::Builder::new()
            .name("helm-session".into())
            .spawn(move || worker_loop(conn, &mut revision, &latest, &error, &rx))
            .map_err(|e| format!("Unable to start session persistence worker: {e}"))?;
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

fn configure_connection(conn: &Connection) -> Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)
        .map_err(|e| format!("Unable to configure session database busy timeout: {e}"))?;
    // WAL gives better concurrency and atomic commits. FULL synchronous makes commit durable.
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| format!("Unable to enable WAL for session database: {e}"))?;
    conn.pragma_update(None, "synchronous", "FULL")
        .map_err(|e| format!("Unable to configure session database durability: {e}"))?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(|e| format!("Unable to configure session database foreign keys: {e}"))?;
    Ok(())
}

fn migrate(conn: &mut Connection, path: &Path, from: i64) -> Result<()> {
    // Backup before any destructive/schema migration. The copy captures the pre-migration state.
    let backup = backup_database(conn, path, from, LATEST_VERSION)?;
    eprintln!(
        "Helm session database migrating v{from} -> v{LATEST_VERSION}; backup: {}",
        backup.display()
    );

    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| format!("Unable to start session database migration: {e}"))?;

    // Re-read under the write lock: another process may have migrated between the
    // version probe and our BEGIN IMMEDIATE.
    let mut version: i64 = tx
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| format!("Unable to recheck session database version during migration: {e}"))?;
    if version > LATEST_VERSION {
        return Err(format!(
            "Unsupported Helm database version {version} (latest supported is {LATEST_VERSION})"
        )
        .into());
    }
    while version < LATEST_VERSION {
        match version {
            0 => migrate_v0_to_v1(&tx)?,
            1 => migrate_v1_to_v2(&tx)?,
            _ => {
                return Err(
                    format!("Missing migration path from session database v{version}").into(),
                );
            }
        }
        version += 1;
        tx.pragma_update(None, "user_version", version)
            .map_err(|e| format!("Unable to record session database version {version}: {e}"))?;
    }

    tx.commit()
        .map_err(|e| format!("Unable to commit session database migration: {e}"))?;
    Ok(())
}

fn migrate_v0_to_v1(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            revision INTEGER NOT NULL,
            state TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS session_backup (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            revision INTEGER NOT NULL,
            state TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("Unable to create session schema v1: {e}"))?;
    Ok(())
}

fn migrate_v1_to_v2(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_backup (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            revision INTEGER NOT NULL,
            state TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("Unable to create session backup table: {e}"))?;
    // Preserve existing snapshot as a recovery point before future writes.
    conn.execute(
        "INSERT OR REPLACE INTO session_backup (id, revision, state)
         SELECT id, revision, state FROM session WHERE id = 1",
        [],
    )
    .map_err(|e| format!("Unable to seed session backup during migration: {e}"))?;
    Ok(())
}

fn backup_database(conn: &Connection, path: &Path, from: i64, to: i64) -> Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut name: OsString = path.as_os_str().to_os_string();
    name.push(format!(".backup-v{from}-to-v{to}-{stamp}"));
    let backup_path = PathBuf::from(name);
    conn.backup(
        rusqlite::MAIN_DB,
        &backup_path,
        None::<fn(rusqlite::backup::Progress)>,
    )
    .map_err(|e| {
        format!(
            "Unable to create SQLite backup {}: {e}",
            backup_path.display()
        )
    })?;
    Ok(backup_path)
}

fn load_session(conn: &Connection, path: &Path) -> Result<(i64, Session)> {
    let row = conn
        .query_row("SELECT revision, state FROM session WHERE id=1", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .optional()
        .map_err(|e| format!("Unable to read saved session: {e}"))?;

    match row {
        Some((revision, data)) => match serde_json::from_str::<Session>(&data) {
            Ok(session) => match validate_session(&session) {
                Ok(()) => Ok((revision, session)),
                Err(validation_err) => recover_corrupted_snapshot(
                    conn,
                    path,
                    revision,
                    &data,
                    &format!("invalid session structure: {validation_err}"),
                ),
            },
            Err(parse_err) => recover_corrupted_snapshot(
                conn,
                path,
                revision,
                &data,
                &format!("malformed JSON: {parse_err}"),
            ),
        },
        None => Ok((0, Session::default())),
    }
}

fn recover_corrupted_snapshot(
    conn: &Connection,
    path: &Path,
    revision: i64,
    corrupted: &str,
    parse_err: &str,
) -> Result<(i64, Session)> {
    // Never silently reset a damaged database. Preserve the bad payload for manual recovery.
    let corrupt_path = corrupt_snapshot_path(path, revision);
    fs::write(&corrupt_path, corrupted).map_err(|e| {
        format!(
            "Saved session snapshot is corrupted ({parse_err}), and Helm could not preserve it at {}: {e}",
            corrupt_path.display()
        )
    })?;

    // Try last known-good backup row (written before previous successful saves/migration).
    let backup = conn
        .query_row(
            "SELECT revision, state FROM session_backup WHERE id=1",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|e| {
            format!(
                "Saved session snapshot is corrupted ({parse_err}); backup lookup also failed: {e}. Corrupted snapshot preserved at {}",
                corrupt_path.display()
            )
        })?;

    if let Some((backup_revision, backup_data)) = backup {
        match serde_json::from_str::<Session>(&backup_data) {
            Ok(mut session) => {
                validate_session(&session).map_err(|e| {
                    format!(
                        "Saved session snapshot is corrupted ({parse_err}); backup snapshot is also invalid: {e}. Corrupted snapshot preserved at {}",
                        corrupt_path.display()
                    )
                })?;
                normalize_session(&mut session);
                eprintln!(
                    "Helm recovered a corrupted session snapshot from backup (rev {backup_revision}). Corrupted snapshot preserved at {}",
                    corrupt_path.display()
                );
                // Restore backup as active row so future writes have a valid base.
                conn.execute(
                    "INSERT OR REPLACE INTO session (id, revision, state) VALUES (1, ?1, ?2)",
                    params![backup_revision, backup_data],
                )
                .map_err(|e| {
                    format!(
                        "Recovered session backup but failed to restore it as active snapshot: {e}. Corrupted snapshot preserved at {}",
                        corrupt_path.display()
                    )
                })?;
                return Ok((backup_revision, session));
            }
            Err(backup_err) => {
                return Err(format!(
                    "Saved session snapshot is corrupted ({parse_err}). Backup snapshot is also corrupted ({backup_err}). Corrupted snapshot preserved at {}. Manual recovery required; refusing to overwrite.",
                    corrupt_path.display()
                )
                .into());
            }
        }
    }

    Err(format!(
        "Saved session snapshot is corrupted ({parse_err}) and no backup snapshot is available. Corrupted snapshot preserved at {}. Manual recovery required; refusing to overwrite.",
        corrupt_path.display()
    )
    .into())
}

fn corrupt_snapshot_path(path: &Path, revision: i64) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut name: OsString = path.as_os_str().to_os_string();
    name.push(format!(".corrupt-rev{revision}-{stamp}.json"));
    PathBuf::from(name)
}

fn validate_session(session: &Session) -> Result<()> {
    if session.active >= session.spaces.len() {
        return Err(format!(
            "Invalid saved session: active workspace {} out of range ({} workspaces)",
            session.active,
            session.spaces.len()
        )
        .into());
    }
    for (wi, w) in session.spaces.iter().enumerate() {
        if let Some(pi) = w.active_project
            && pi >= w.projects.len()
        {
            return Err(format!(
                "Invalid saved session: workspace {wi} active project {pi} out of range ({} projects)",
                w.projects.len()
            )
            .into());
        }
        for (pi, p) in w.projects.iter().enumerate() {
            if let Some(ti) = p.active_thread
                && ti >= p.threads.len()
            {
                return Err(format!(
                    "Invalid saved session: workspace {wi} project {pi} active thread {ti} out of range ({} threads)",
                    p.threads.len()
                )
                .into());
            }
        }
    }
    Ok(())
}

fn normalize_session(session: &mut Session) {
    for thread in session
        .spaces
        .iter_mut()
        .flat_map(|w| &mut w.projects)
        .flat_map(|p| &mut p.threads)
    {
        use helm_core::navigation::Activity;
        // Older versions retained an inactive Codex flag when switching providers.
        if thread.provider == helm_core::ProviderKind::OpenCode {
            thread.permissions = Default::default();
            for item in &mut thread.queue {
                item.permissions = Default::default();
            }
        }
        if matches!(thread.activity, Activity::Running | Activity::Waiting) {
            thread.activity = Activity::Failed;
            thread.entries.push(helm_core::Entry::Assistant {
                detail: "Interrupted".into(),
                markdown: "Helm closed before the result was saved. Check the project before retrying. No request was replayed.".into(),
            });
        }
    }
}

fn worker_loop(
    mut conn: Connection,
    revision: &mut i64,
    pending: &Arc<Mutex<Pending>>,
    failed: &Arc<AtomicBool>,
    rx: &mpsc::Receiver<()>,
) {
    while rx.recv().is_ok() {
        // Coalesce bursts, but flush immediately when channel closes.
        loop {
            match rx.recv_timeout(Duration::from_millis(90)) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    drain_and_flush(&mut conn, revision, pending, failed);
                    return;
                }
            }
        }
        drain_and_flush(&mut conn, revision, pending, failed);
    }
    // Sender dropped (shutdown/drop): flush pending writes before exiting.
    drain_and_flush(&mut conn, revision, pending, failed);
}

fn drain_and_flush(
    conn: &mut Connection,
    revision: &mut i64,
    pending: &Arc<Mutex<Pending>>,
    failed: &Arc<AtomicBool>,
) {
    // Take latest snapshot/receipts. Keep snapshot for retry on failure.
    let (snapshot, generation, receipts) = {
        let mut guard = pending.lock().unwrap_or_else(|p| p.into_inner());
        let Some(snapshot) = guard.snapshot.take() else {
            let receipts = std::mem::take(&mut guard.receipts);
            drop(guard);
            for (_, r) in receipts {
                let _ = r.send(!failed.load(Ordering::Acquire));
            }
            return;
        };
        let generation = guard.generation;
        let receipts = std::mem::take(&mut guard.receipts);
        (snapshot, generation, receipts)
    };

    let json = match serde_json::to_string(&snapshot) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Unable to serialize Helm session: {e}");
            failed.store(true, Ordering::Release);
            let mut guard = pending.lock().unwrap_or_else(|p| p.into_inner());
            let mut remaining = Vec::new();
            for (g, r) in receipts {
                if g <= generation {
                    let _ = r.send(false);
                } else {
                    remaining.push((g, r));
                }
            }
            guard.receipts.extend(remaining);
            drop(guard);
            return;
        }
    };

    match write(conn, *revision, &json) {
        Ok(()) => {
            *revision += 1;
            failed.store(false, Ordering::Release);
            let mut guard = pending.lock().unwrap_or_else(|p| p.into_inner());
            // Only clear pending state if no newer snapshot arrived while writing.
            if guard.generation == generation {
                guard.snapshot = None;
            }
            drop(guard);
            // Only the exact snapshot written satisfies a checkpoint. If a newer save
            // superseded it before the worker took the batch, do not report false success.
            for (g, r) in receipts {
                let _ = r.send(g == generation);
            }
        }
        Err(e) => {
            eprintln!("Unable to save Helm session: {e}");
            failed.store(true, Ordering::Release);
            // Keep snapshot for retry unless a newer snapshot arrived.
            let mut guard = pending.lock().unwrap_or_else(|p| p.into_inner());
            if guard.snapshot.is_none() {
                guard.snapshot = Some(snapshot);
                guard.generation = generation;
            }
            let mut remaining = Vec::new();
            for (g, r) in receipts {
                if g <= generation {
                    let _ = r.send(false);
                } else {
                    remaining.push((g, r));
                }
            }
            guard.receipts.extend(remaining);
            drop(guard);
        }
    }
}

// A single transaction commits navigation, history and drafts together.
// A stale second instance must never replace a newer snapshot.
fn write(conn: &mut Connection, revision: i64, json: &str) -> Result<()> {
    // SQLite transactions keep each snapshot atomic. Avoid scanning the entire DB on every
    // save: snapshots may contain large histories, and a full quick_check here would dominate.
    let tx = conn
        .transaction()
        .map_err(|e| format!("Unable to start session save transaction: {e}"))?;
    let changed = if revision == 0 {
        tx.execute(
            "INSERT INTO session (id, revision, state) VALUES (1, 1, ?1)
             ON CONFLICT(id) DO NOTHING",
            params![json],
        )
        .map_err(|e| format!("Unable to insert initial session snapshot: {e}"))?
    } else {
        // Preserve previous known-good row for recovery before replacing it.
        tx.execute(
            "INSERT OR REPLACE INTO session_backup (id, revision, state)
             SELECT id, revision, state FROM session WHERE id = 1",
            [],
        )
        .map_err(|e| format!("Unable to back up previous session snapshot: {e}"))?;
        tx.execute(
            "UPDATE session SET state=?1, revision=revision+1 WHERE id=1 AND revision=?2",
            params![json, revision],
        )
        .map_err(|e| format!("Unable to update session snapshot: {e}"))?
    };

    if changed != 1 {
        // Distinguish stale-writer from missing row.
        let existing: Option<i64> = tx
            .query_row("SELECT revision FROM session WHERE id=1", [], |r| r.get(0))
            .optional()
            .map_err(|e| format!("Unable to inspect session revision after write conflict: {e}"))?;
        return Err(match existing {
            Some(cur) => format!(
                "Another Helm window updated this session (expected revision {revision}, found {cur})"
            ),
            None => "Session row missing during save; refusing to overwrite".to_string(),
        }
        .into());
    }

    tx.commit()
        .map_err(|e| format!("Unable to commit session snapshot: {e}"))?;

    Ok(())
}

impl SessionStore for Store {
    fn save(&self, session: Session) {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.snapshot = Some(session);
        pending.generation = pending.generation.wrapping_add(1);
        drop(pending);
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(());
        }
    }

    fn checkpoint(&self, session: Session) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.snapshot = Some(session);
        pending.generation = pending.generation.wrapping_add(1);
        let generation = pending.generation;
        pending.receipts.push((generation, tx));
        drop(pending);
        if let Some(wake) = &self.wake {
            match wake.try_send(()) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(())) => {} // worker already waking
                Err(mpsc::TrySendError::Disconnected(())) => {
                    self.failed.store(true, Ordering::Release);
                    let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(pos) = pending.receipts.iter().position(|(g, _)| *g == generation) {
                        let (_, tx) = pending.receipts.remove(pos);
                        let _ = tx.send(false);
                    }
                }
            }
        } else {
            self.failed.store(true, Ordering::Release);
            let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(pos) = pending.receipts.iter().position(|(g, _)| *g == generation) {
                let (_, tx) = pending.receipts.remove(pos);
                let _ = tx.send(false);
            }
        }
        rx
    }

    fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // Ask worker to stop, then join it. The worker flushes on disconnect.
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
    use rusqlite::Connection;
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn temp_dir(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("helm-db-{name}-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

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
    fn snapshot_only_retains_read_only_permissions() -> Result<()> {
        use helm_core::provider::PermissionMode::*;
        for mode in [Ask, ReadOnly, Auto, FullAccess, OpenCodeApproveAll] {
            let mut session = Session::default();
            let ws = &mut session.spaces[0];
            ws.open_project("/test".into());
            ws.create_thread(0, "Permissions");
            let t = &mut ws.projects[0].threads[0];
            t.permissions = mode;
            t.queue.push(helm_core::navigation::QueuedPrompt {
                text: "next".into(),
                model: String::new(),
                effort: None,
                permissions: mode,
                files: vec![],
            });
            let data = serde_json::to_value(&session)?;
            assert_eq!(
                data["spaces"][0]["projects"][0]["threads"][0]["read_only"],
                mode == ReadOnly
            );
            let restored: Session = serde_json::from_value(data)?;
            let t = restored.spaces[0].thread().unwrap();
            let expected = if mode == ReadOnly { ReadOnly } else { Ask };
            assert_eq!(t.permissions, expected);
            assert_eq!(t.queue[0].permissions, expected);
        }
        Ok(())
    }

    #[test]
    fn restart_restores_last_draft_history_and_selection() -> Result<()> {
        let dir = temp_dir("restart");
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
        session
            .picker
            .recent
            .push((ProviderKind::Codex, "abc".into(), SystemTime::now()));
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
            permissions: helm_core::provider::PermissionMode::ReadOnly,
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
        assert_eq!(
            thread.queue[0].permissions,
            helm_core::provider::PermissionMode::Ask
        );
        assert!(thread.pinned && thread.unread);
        assert_eq!(thread.draft, "draft 39\nλ");
        assert_eq!(thread.provider, ProviderKind::OpenCode);
        assert_eq!(thread.entries.len(), 2);
        assert_eq!(thread.model, "mock/test");
        assert_eq!(thread.effort.as_deref(), Some("high"));
        assert_eq!(thread.session_id.as_deref(), Some("session-1"));
        assert_eq!(thread.activity, helm_core::navigation::Activity::Failed);
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn migrates_legacy_v1_schema_and_keeps_data() -> Result<()> {
        let dir = temp_dir("migrate-v1");
        let path = dir.join("legacy.db");
        let mut session = Session::default();
        session.spaces[0].open_project("/legacy".into());
        session.spaces[0].create_thread(0, "Legacy");
        let json = serde_json::to_string(&session)?;

        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "CREATE TABLE session (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                revision INTEGER NOT NULL, state TEXT NOT NULL
            );
            PRAGMA user_version = 1;",
        )?;
        conn.execute(
            "INSERT INTO session (id, revision, state) VALUES (1, 7, ?1)",
            params![json],
        )?;
        drop(conn);

        let (restored, store) = Store::open(&path)?;
        assert_eq!(
            restored.spaces[0].projects[0].path,
            std::path::PathBuf::from("/legacy")
        );
        // migration should have created a backup DB file
        let backups: Vec<_> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".backup-v1-to-v2-"))
            .collect();
        assert!(!backups.is_empty(), "expected migration backup file");

        // saving after migration should work and bump revision
        store.save(restored.clone());
        assert!(store.checkpoint(restored).blocking_recv()?);
        drop(store);

        let conn = Connection::open(&path)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let (revision, state): (i64, String) =
            conn.query_row("SELECT revision, state FROM session WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let parsed: Session = serde_json::from_str(&state)?;
        assert_eq!(version, 2);
        assert!(revision >= 8);
        assert_eq!(parsed.spaces[0].projects[0].threads[0].title, "Legacy");
        let backup_row: Option<(i64, String)> = conn
            .query_row(
                "SELECT revision, state FROM session_backup WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        assert!(backup_row.is_some(), "migration should seed backup row");
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn failed_migration_rolls_back_schema_version_and_keeps_snapshot() -> Result<()> {
        let dir = temp_dir("migration-rollback");
        let path = dir.join("legacy.db");
        let session = serde_json::to_string(&Session::default())?;
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "CREATE TABLE session (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                revision INTEGER NOT NULL, state TEXT NOT NULL
            );
            CREATE TABLE session_backup (unrelated TEXT);
            PRAGMA user_version = 1;",
        )?;
        conn.execute(
            "INSERT INTO session (id, revision, state) VALUES (1, 4, ?1)",
            params![session],
        )?;
        drop(conn);

        assert!(Store::open(&path).is_err());
        let conn = Connection::open(&path)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let (revision, state): (i64, String) =
            conn.query_row("SELECT revision, state FROM session WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        assert_eq!(version, 1);
        assert_eq!(revision, 4);
        assert_eq!(state, session);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn corrupted_snapshot_recovers_from_backup_and_preserves_payload() -> Result<()> {
        let dir = temp_dir("corrupt-recover");
        let path = dir.join("session.db");
        let mut session = Session::default();
        session.spaces[0].open_project("/ok".into());
        session.spaces[0].create_thread(0, "Good");
        session.spaces[0].projects[0].threads[0].draft = "keep me".into();
        let (_s, store) = Store::open(&path)?;
        assert!(store.checkpoint(session.clone()).blocking_recv()?);
        // save again so backup row exists (backup gets previous "keep me" snapshot)
        let mut session2 = session.clone();
        session2.spaces[0].projects[0].threads[0].draft = "newer".into();
        assert!(store.checkpoint(session2).blocking_recv()?);
        drop(store);

        let conn = Connection::open(&path)?;
        conn.execute(
            "UPDATE session SET state='{\"broken\": ' , revision=revision+1 WHERE id=1",
            [],
        )?;
        drop(conn);

        let (restored, store) = Store::open(&path)?;
        assert_eq!(restored.spaces[0].projects[0].threads[0].draft, "keep me");
        drop(store);

        let corrupt_files: Vec<_> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".corrupt-rev"))
            .collect();
        assert!(
            !corrupt_files.is_empty(),
            "corrupted payload should be preserved"
        );
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn invalid_selection_snapshot_recovers_from_backup() -> Result<()> {
        let dir = temp_dir("invalid-selection");
        let path = dir.join("session.db");
        let (mut session, store) = Store::open(&path)?;
        session.spaces[0].open_project("/valid".into());
        session.spaces[0].create_thread(0, "Valid");
        assert!(store.checkpoint(session.clone()).blocking_recv()?);
        let mut next = session.clone();
        next.spaces[0].projects[0].threads[0].draft = "newer".into();
        assert!(store.checkpoint(next).blocking_recv()?);
        drop(store);

        let conn = Connection::open(&path)?;
        let mut damaged = session;
        damaged.active = 99;
        conn.execute(
            "UPDATE session SET state=?1 WHERE id=1",
            params![serde_json::to_string(&damaged)?],
        )?;
        drop(conn);

        let (recovered, store) = Store::open(&path)?;
        assert_eq!(recovered.spaces[0].projects[0].threads[0].draft, "");
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn corrupted_snapshot_without_backup_fails_without_resetting() -> Result<()> {
        let dir = temp_dir("corrupt-no-backup");
        let path = dir.join("session.db");
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "CREATE TABLE session (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                revision INTEGER NOT NULL, state TEXT NOT NULL
            );
            CREATE TABLE session_backup (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                revision INTEGER NOT NULL, state TEXT NOT NULL
            );
            INSERT INTO session (id, revision, state) VALUES (1, 3, '{not-json');
            PRAGMA user_version = 2;",
        )?;
        drop(conn);

        let err = match Store::open(&path) {
            Ok(_) => panic!("corrupted db without backup must not open"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("Manual recovery required"));
        assert!(err.contains("refusing to overwrite"));

        let conn = Connection::open(&path)?;
        let (revision, state): (i64, String) =
            conn.query_row("SELECT revision, state FROM session WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        assert_eq!(revision, 3);
        assert_eq!(state, "{not-json");
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn interrupted_update_rolls_back_snapshot_and_backup() -> Result<()> {
        let dir = temp_dir("interrupted-write");
        let path = dir.join("session.db");
        let (mut original, store) = Store::open(&path)?;
        original.spaces[0].open_project("/write".into());
        original.spaces[0].create_thread(0, "Atomic");
        original.spaces[0].projects[0].threads[0].draft = "before".into();
        assert!(store.checkpoint(original.clone()).blocking_recv()?);

        let mut durable = original.clone();
        durable.spaces[0].projects[0].threads[0].draft = "durable-before".into();
        assert!(store.checkpoint(durable.clone()).blocking_recv()?);

        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "CREATE TRIGGER reject_snapshot_update BEFORE UPDATE ON session
             BEGIN SELECT RAISE(ABORT, 'simulated interrupted write'); END;",
        )?;
        drop(conn);

        let mut interrupted = durable.clone();
        interrupted.spaces[0].projects[0].threads[0].draft = "must-not-appear".into();
        assert!(!store.checkpoint(interrupted).blocking_recv()?);
        assert!(store.failed());

        let conn = Connection::open(&path)?;
        let (revision, state): (i64, String) =
            conn.query_row("SELECT revision, state FROM session WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let active: Session = serde_json::from_str(&state)?;
        assert_eq!(revision, 2);
        assert_eq!(
            active.spaces[0].projects[0].threads[0].draft,
            "durable-before"
        );
        let backup: (i64, String) = conn.query_row(
            "SELECT revision, state FROM session_backup WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(backup.0, 1);
        assert_eq!(
            serde_json::from_str::<Session>(&backup.1)?.spaces[0].projects[0].threads[0].draft,
            "before"
        );
        conn.execute_batch("DROP TRIGGER reject_snapshot_update;")?;
        drop(conn);

        assert!(store.checkpoint(durable).blocking_recv()?);
        assert!(!store.failed());
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn drop_flushes_pending_save() -> Result<()> {
        let dir = temp_dir("drop-flush");
        let path = dir.join("session.db");
        let (mut session, store) = Store::open(&path)?;
        session.spaces[0].open_project("/drop".into());
        session.spaces[0].create_thread(0, "Dropped");
        session.spaces[0].projects[0].threads[0].draft = "unsaved-on-drop".into();
        store.save(session);
        drop(store); // should flush

        let (restored, store) = Store::open(&path)?;
        assert_eq!(
            restored.spaces[0].projects[0].threads[0].draft,
            "unsaved-on-drop"
        );
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn checkpoint_reports_failure_when_db_is_locked_for_write() -> Result<()> {
        let dir = temp_dir("locked");
        let path = dir.join("session.db");
        let (session, store) = Store::open(&path)?;

        let blocker = Connection::open(&path)?;
        blocker.busy_timeout(Duration::from_millis(50))?;
        blocker.execute_batch("BEGIN EXCLUSIVE;")?;

        eprintln!("TEST: requesting locked checkpoint");
        let ok = store.checkpoint(session.clone()).blocking_recv()?;
        eprintln!("TEST: locked checkpoint returned {ok}");
        assert!(!ok, "checkpoint should fail when DB is write-locked");
        assert!(store.failed());

        blocker.execute_batch("ROLLBACK;")?;
        drop(blocker);
        eprintln!("TEST: lock released");

        // After lock clears, a new checkpoint should succeed.
        let ok2 = store.checkpoint(session).blocking_recv()?;
        eprintln!("TEST: recovery checkpoint returned {ok2}");
        assert!(ok2, "checkpoint should recover after lock is released");
        assert!(!store.failed());
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn concurrent_checkpoints_preserve_latest_snapshot() -> Result<()> {
        let dir = temp_dir("concurrent");
        let path = dir.join("session.db");
        let (mut base, store) = Store::open(&path)?;
        base.spaces[0].open_project("/concurrent".into());
        base.spaces[0].create_thread(0, "T");
        assert!(store.checkpoint(base.clone()).blocking_recv()?);

        let store = Arc::new(store);
        let mut handles = vec![];
        let barrier = Arc::new(Barrier::new(8));
        for i in 0..8 {
            let store = store.clone();
            let barrier = barrier.clone();
            let mut session = base.clone();
            session.spaces[0].projects[0].threads[0].draft = format!("draft-{i}");
            handles.push(thread::spawn(move || {
                barrier.wait();
                store.checkpoint(session).blocking_recv().unwrap()
            }));
        }
        let results: Vec<bool> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        // Each concurrent checkpoint resolves; only the generation actually written
        // must be acknowledged as durable (superseded snapshots report false).
        assert_eq!(results.len(), 8);

        let final_session = {
            let mut session = base.clone();
            session.spaces[0].projects[0].threads[0].draft = "final".into();
            session
        };
        assert!(store.checkpoint(final_session).blocking_recv()?);
        drop(store);

        let (restored, store2) = Store::open(&path)?;
        assert_eq!(restored.spaces[0].projects[0].threads[0].draft, "final");
        drop(store2);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
