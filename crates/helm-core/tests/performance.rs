#![allow(clippy::print_stdout)]

use std::{
    fs,
    hint::black_box,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use helm_core::{git, navigation::Workspace};

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("helm-bench-{label}-{}-{nonce}", std::process::id()));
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

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status()
        .expect("start git");
    assert!(status.success(), "git command failed: {args:?}");
}

fn init_repo(root: &Path) {
    fs::create_dir_all(root).expect("create repository");
    git(root, &["init", "-q", "-b", "bench"]);
    git(root, &["config", "user.name", "Helm benchmark"]);
    git(root, &["config", "user.email", "bench@example.invalid"]);
    git(root, &["config", "core.hooksPath", "/dev/null"]);
    git(root, &["config", "commit.gpgSign", "false"]);
}

fn rss_high_water_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("VmHWM:")
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse().ok())
    })
}

#[test]
#[ignore = "performance benchmark; run scripts/benchmarks/run.sh inside nix develop"]
fn backend_navigation_and_git_benchmarks() {
    let mut workspace = Workspace::new("Benchmark".into());
    for p in 0..100 {
        let project = workspace.open_project(format!("/bench/project-{p:03}").into());
        for t in 0..100 {
            workspace.create_thread(project, &format!("thread-{t:03}"));
            if t % 20 == 0 {
                workspace.projects[project].threads[t].title = format!("needle-{t:03}");
            }
        }
    }
    println!(
        "DATA navigation projects={} threads={} query=needle",
        workspace.projects.len(),
        workspace
            .projects
            .iter()
            .map(|p| p.threads.len())
            .sum::<usize>()
    );
    timed("navigation.matches_100x100", 15, || {
        black_box(workspace.matches("needle"));
    });
    let mut index = 0;
    timed("navigation.select_100x100", 1000, || {
        let project = index % workspace.projects.len();
        let thread = (index / workspace.projects.len()) % 100;
        workspace.select(project, thread);
        black_box(workspace.thread());
        index += 1;
    });

    let git_root = Scratch::new("git-status");
    init_repo(&git_root.0);
    for i in 0..2000 {
        fs::write(
            git_root.0.join(format!("untracked-{i:04}.txt")),
            "fixture\n",
        )
        .expect("write status fixture");
    }
    let repository = git::Repository::load(&git_root.0).expect("load large repository");
    println!(
        "DATA git_status tracked=0 untracked={} changes={}",
        repository.files.len(),
        repository.changes.len()
    );
    timed("git.status_2000_untracked", 7, || {
        black_box(git::Repository::load(&git_root.0).expect("git status"));
    });

    let source_root = Scratch::new("git-source");
    init_repo(&source_root.0);
    let source_path = Path::new("large-source.txt");
    fs::write(source_root.0.join(source_path), vec![b'x'; 2 * 1024 * 1024])
        .expect("write source fixture");
    let source = git::Repository::load(&source_root.0).expect("load source repository");
    println!(
        "DATA source_preview bytes=2097152 status={}",
        source.changes[0].status
    );
    timed("git.source_preview_2MiB", 15, || {
        black_box(git::source(&source_root.0, source_path).expect("source preview"));
    });

    let diff_root = Scratch::new("git-diff");
    init_repo(&diff_root.0);
    let diff_path = Path::new("large-diff.txt");
    let row_len = 8 * 1024;
    let before = format!("{}\n", "a".repeat(row_len)).repeat(64);
    let after = format!("{}\n", "b".repeat(row_len)).repeat(64);
    fs::write(diff_root.0.join(diff_path), &before).expect("write base diff fixture");
    git(&diff_root.0, &["add", "--", "large-diff.txt"]);
    git(&diff_root.0, &["commit", "-qm", "benchmark base"]);
    fs::write(diff_root.0.join(diff_path), &after).expect("write changed diff fixture");
    let changes = git::Repository::load(&diff_root.0).expect("load diff repository");
    let change = changes.changes[0].clone();
    let patch = git::patch(&diff_root.0, &change).expect("large patch");
    println!(
        "DATA diff source_bytes={} patch_bytes={}",
        after.len(),
        patch.len()
    );
    timed("git.patch_512KiB_source", 7, || {
        black_box(git::patch(&diff_root.0, &change).expect("patch preview"));
    });

    if let Some(kib) = rss_high_water_kib() {
        println!("MEMORY core_process_vm_hwm_kib={kib}");
    } else {
        println!("MEMORY core_process_vm_hwm=unavailable");
    }
}
