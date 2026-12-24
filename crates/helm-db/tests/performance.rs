#![allow(clippy::print_stdout)]

use std::{
    fs,
    hint::black_box,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use helm_core::{Entry, ProviderKind, Session, SessionStore};
use helm_db::Store;

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "helm-db-bench-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create benchmark directory");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn timed(label: &str, samples: usize, mut operation: impl FnMut()) {
    let mut elapsed = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        operation();
        elapsed.push(start.elapsed());
    }
    elapsed.sort_unstable();
    let median = elapsed[elapsed.len() / 2];
    let p95 = elapsed[((elapsed.len() * 95).div_ceil(100) - 1).min(elapsed.len() - 1)];
    println!(
        "BENCH {label} n={samples} median_us={:.3} p95_us={:.3} min_us={:.3} max_us={:.3}",
        median.as_secs_f64() * 1_000_000.0,
        p95.as_secs_f64() * 1_000_000.0,
        elapsed[0].as_secs_f64() * 1_000_000.0,
        elapsed[elapsed.len() - 1].as_secs_f64() * 1_000_000.0,
    );
}

fn session_with_messages(messages: usize) -> Session {
    let mut session = Session::default();
    let workspace = &mut session.spaces[0];
    let project = workspace.open_project("/benchmark/project".into());
    workspace.create_thread(project, "Synthetic history");
    let thread = &mut workspace.projects[project].threads[0];
    thread.provider = ProviderKind::Codex;
    thread.entries.reserve(messages);
    for i in 0..messages {
        let message = format!("Synthetic history entry {i:05}: repeatable benchmark payload.");
        if i % 2 == 0 {
            thread.entries.push(Entry::User {
                tokens: None,
                detail: "bench".into(),
                text: message,
            });
        } else {
            thread.entries.push(Entry::Assistant {
                detail: "bench".into(),
                markdown: message,
            });
        }
    }
    session
}

fn rss_high_water_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("VmHWM:")
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse().ok())
    })
}

fn checkpoint(path: &std::path::Path, session: Session) {
    let store = Store::open(path).expect("open database").1;
    assert!(
        store
            .checkpoint(session)
            .blocking_recv()
            .expect("checkpoint reply")
    );
    drop(store);
}

#[test]
#[ignore = "performance benchmark; run scripts/benchmarks/run.sh inside nix develop"]
fn backend_session_and_database_benchmarks() {
    println!(
        "DATA timer=std::time::Instant; percentile=nearest-rank; sqlite=default Store settings"
    );
    let mut sessions = Vec::new();
    for messages in [100, 1_000, 10_000] {
        let session = session_with_messages(messages);
        let encoded = serde_json::to_vec(&session).expect("encode fixture");
        println!(
            "DATA history messages={messages} json_bytes={} tool_output_bytes=0",
            encoded.len()
        );
        timed(&format!("session.serialize_{messages}"), 7, || {
            black_box(serde_json::to_vec(black_box(&session)).expect("serialize"));
        });
        timed(&format!("session.deserialize_{messages}"), 7, || {
            black_box(serde_json::from_slice::<Session>(black_box(&encoded)).expect("deserialize"));
        });
        sessions.push((messages, session));
    }

    let mut tool_session = session_with_messages(100);
    tool_session.spaces[0].projects[0].threads[0]
        .entries
        .push(Entry::Tool {
            summary: "large tool result".into(),
            detail: "synthetic output".into(),
            output: "0123456789abcdef".repeat(64 * 1024),
            failed: false,
            exit_code: Some(0),
        });
    let tool_json = serde_json::to_vec(&tool_session).expect("serialize tool fixture");
    println!(
        "DATA tool_output raw_bytes=1048576 json_bytes={}",
        tool_json.len()
    );
    timed("session.serialize_1MiB_tool_output", 5, || {
        black_box(serde_json::to_vec(black_box(&tool_session)).expect("serialize tool output"));
    });
    timed("session.deserialize_1MiB_tool_output", 5, || {
        black_box(
            serde_json::from_slice::<Session>(black_box(&tool_json))
                .expect("deserialize tool output"),
        );
    });

    let cold = Scratch::new("cold-start");
    let mut next_cold = 0;
    timed("db.startup_empty_schema", 7, || {
        let path = cold.0.join(format!("empty-{next_cold}.sqlite3"));
        next_cold += 1;
        let (restored, store) = Store::open(&path).expect("cold startup");
        black_box(restored);
        drop(store);
    });

    let database = Scratch::new("history");
    for (messages, session) in &sessions {
        let path = database.0.join(format!("history-{messages}.sqlite3"));
        checkpoint(&path, session.clone());
        let store = Store::open(&path).expect("open saved fixture").1;
        let save_snapshots: Vec<_> = (0..20).map(|_| session.clone()).collect();
        let mut saves = save_snapshots.into_iter();
        timed(&format!("db.save_enqueue_{messages}"), 20, || {
            store.save(saves.next().expect("prebuilt snapshot"));
        });
        assert!(
            store
                .checkpoint(session.clone())
                .blocking_recv()
                .expect("flush saves")
        );

        let mut checkpoint_session = session.clone();
        timed(&format!("db.checkpoint_durable_{messages}"), 3, || {
            checkpoint_session.spaces[0].projects[0].threads[0]
                .draft
                .push('x');
            assert!(
                store
                    .checkpoint(checkpoint_session.clone())
                    .blocking_recv()
                    .expect("durable checkpoint")
            );
        });
        drop(store);

        timed(&format!("db.restore_open_{messages}"), 7, || {
            let (restored, store) = Store::open(&path).expect("restore session");
            assert_eq!(
                restored.spaces[0].projects[0].threads[0].entries.len(),
                *messages
            );
            black_box(restored);
            drop(store);
        });
    }

    if let Some(kib) = rss_high_water_kib() {
        println!("MEMORY db_process_vm_hwm_kib={kib}");
    } else {
        println!("MEMORY db_process_vm_hwm=unavailable");
    }
}
