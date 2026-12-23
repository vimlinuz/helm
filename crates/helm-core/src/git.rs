//! Local Git operations. Call only from background workers.
pub mod worktrees;
use std::{
    ffi::OsStr,
    fs,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Result<T> = std::result::Result<T, String>;
const MAX_PATCH: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub old: Option<PathBuf>,
    pub status: char,
    pub staged: bool,
    pub counts: Option<(usize, usize)>,
}

pub struct Repository {
    pub root: PathBuf,
    pub branch: String,
    pub changes: Vec<Change>,
    pub files: Vec<PathBuf>,
}

fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
    ] {
        cmd.env_remove(key);
    }
    cmd.current_dir(root)
        .args([
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "color.ui=false",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    cmd
}

fn output(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd.output().map_err(|e| format!("Cannot start Git: {e}"))?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .trim()
            .chars()
            .take(500)
            .collect());
    }
    Ok(result.stdout)
}

fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

impl Repository {
    pub fn load(project: &Path) -> Result<Self> {
        let raw = output(git(project).args(["rev-parse", "--show-toplevel"]))?;
        let root = path(raw.strip_suffix(b"\n").unwrap_or(&raw));
        let raw = output(git(&root).args([
            "status",
            "--porcelain=v1",
            "--branch",
            "-z",
            "--untracked-files=all",
        ]))?;
        let mut records = raw.split(|b| *b == 0);
        let head = String::from_utf8_lossy(records.next().unwrap_or_default());
        let branch = head
            .trim_start_matches("## ")
            .trim_start_matches("No commits yet on ")
            .split("...")
            .next()
            .unwrap_or_default()
            .to_string();
        let mut changes = Vec::new();
        while let Some(record) = records.next() {
            if record.len() < 4 {
                continue;
            }
            let name = path(&record[3..]);
            let renamed = record[..2].iter().any(|b| matches!(b, b'R' | b'C'));
            let old = if renamed {
                records.next().map(path)
            } else {
                None
            };
            if matches!(
                &record[..2],
                b"DD" | b"AU" | b"UD" | b"UA" | b"DU" | b"AA" | b"UU"
            ) {
                changes.push(Change {
                    path: name,
                    old: None,
                    staged: false,
                    status: 'U',
                    counts: None,
                });
                continue;
            }
            for (i, &kind) in record[..2].iter().enumerate() {
                if kind == b' ' || (i == 0 && kind == b'?') {
                    continue;
                }
                changes.push(Change {
                    path: name.clone(),
                    old: if matches!(kind, b'R' | b'C') {
                        old.clone()
                    } else {
                        None
                    },
                    staged: i == 0,
                    status: kind as char,
                    counts: None,
                });
            }
        }
        changes.sort_by_key(|c| !c.staged);
        for staged in [true, false] {
            let mut cmd = git(&root);
            cmd.args(["diff", "--no-ext-diff", "--no-textconv", "--numstat", "-z"]);
            if staged {
                cmd.arg("--cached");
            }
            let data = output(&mut cmd)?;
            let mut stats = data.split(|b| *b == 0);
            let mut counts = std::collections::HashMap::new();
            while let Some(row) = stats.next() {
                let mut f = row.splitn(3, |b| *b == b'\t');
                let (Some(a), Some(d), Some(file)) = (f.next(), f.next(), f.next()) else {
                    continue;
                };
                let file = if file.is_empty() {
                    stats.next();
                    stats.next().unwrap_or_default()
                } else {
                    file
                };
                if let (Ok(a), Ok(d)) = (
                    String::from_utf8_lossy(a).parse(),
                    String::from_utf8_lossy(d).parse(),
                ) {
                    counts.insert(path(file), (a, d));
                }
            }
            for c in changes.iter_mut().filter(|c| c.staged == staged) {
                c.counts = counts.remove(&c.path);
            }
        }
        let mut files: Vec<_> = output(git(&root).args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ]))?
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(path)
        .collect();
        files.sort();
        files.dedup();
        Ok(Self {
            root,
            branch,
            changes,
            files,
        })
    }
}

pub fn source(root: &Path, file: &Path) -> Result<String> {
    let full = root.join(file);
    let meta = full.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || !full.canonicalize().is_ok_and(|p| p.starts_with(root)) {
        return Err("Preview requires a regular file inside this repository".into());
    }
    if meta.len() > MAX_PATCH {
        return Err("File exceeds the 2 MiB preview limit".into());
    }
    let mut data = Vec::new();
    fs::File::open(full)
        .and_then(|f| f.take(MAX_PATCH + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    text(data)
}

fn text(bytes: Vec<u8>) -> Result<String> {
    if bytes.len() as u64 > MAX_PATCH {
        return Err("Preview exceeds 2 MiB".into());
    }
    if bytes.contains(&0) {
        return Err("Binary file".into());
    }
    String::from_utf8(bytes).map_err(|_| "Preview requires UTF-8 text".into())
}

pub fn patch(root: &Path, change: &Change) -> Result<String> {
    let mut cmd = git(root);
    cmd.args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--default-prefix",
    ]);
    if change.staged {
        cmd.arg("--cached");
    }
    if change.status == '?' {
        let meta = root
            .join(&change.path)
            .symlink_metadata()
            .map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("No regular file to preview".into());
        }
        if meta.len() > MAX_PATCH {
            return Err("Preview exceeds 2 MiB".into());
        }
        cmd.args(["--no-index", "--", "/dev/null"]);
    } else {
        cmd.arg("--");
        if let Some(old) = &change.old {
            cmd.arg(old);
        }
    }
    let mut child = cmd
        .arg(&change.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(MAX_PATCH + 1)
        .read_to_end(&mut data);
    let status = child.wait().map_err(|e| e.to_string())?;
    read.map_err(|e| e.to_string())?;
    if data.len() as u64 <= MAX_PATCH
        && !status.success()
        && !(change.status == '?' && status.code() == Some(1))
    {
        return Err("Cannot read this patch. Refresh changes.".into());
    }
    text(data)
}

pub enum Action {
    Stage(Change),
    Unstage(Change),
    Discard(Change),
    Commit(String),
}
pub fn apply(root: &Path, action: Action) -> Result<()> {
    let mut cmd = git(root);
    match action {
        Action::Stage(c) => {
            cmd.args(["add", "--"]).arg(c.path);
        }
        Action::Unstage(c) => {
            cmd.args(["reset", "--quiet", "--"]).arg(c.path);
            if let Some(old) = c.old {
                cmd.arg(old);
            }
        }
        Action::Discard(c) if !c.staged && matches!(c.status, 'M' | 'D') => {
            cmd.args(["restore", "--worktree", "--"]).arg(c.path);
        }
        Action::Discard(_) => return Err("Cannot discard this change".into()),
        Action::Commit(message) => {
            cmd.args(["commit", "-m", message.trim()]);
        }
    }
    output(&mut cmd).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_staged_and_working_copies() -> Result<()> {
        let root = std::env::temp_dir().join(format!("helm-git-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        output(git(&root).args(["init", "-q", "-b", "topic"]))?;
        for (key, value) in [
            ("user.name", "Helm test"),
            ("user.email", "helm@example.invalid"),
            ("core.hooksPath", "/dev/null"),
            ("commit.gpgSign", "false"),
        ] {
            output(git(&root).args(["config", key, value]))?;
        }
        let file = root.join("a [test].rs");
        fs::write(&file, "one\n").unwrap();
        let repo = Repository::load(&root)?;
        assert_eq!(repo.branch, "topic");
        assert_eq!(repo.changes.len(), 1);
        let untracked = repo.changes[0].clone();
        assert!(patch(&root, &untracked)?.contains("+one"));
        assert!(apply(&root, Action::Discard(untracked.clone())).is_err());
        apply(&root, Action::Stage(untracked))?;
        apply(&root, Action::Commit("first".into()))?;
        assert!(Repository::load(&root)?.changes.is_empty());
        fs::write(&file, "two\n").unwrap();
        apply(
            &root,
            Action::Stage(Repository::load(&root)?.changes.remove(0)),
        )?;
        fs::write(&file, "three\n").unwrap();
        let repo = Repository::load(&root)?;
        assert_eq!(repo.changes.len(), 2);
        assert_eq!(repo.changes[0].counts, Some((1, 1)));
        assert!(patch(&root, &repo.changes[0])?.contains("+two"));
        assert!(patch(&root, &repo.changes[1])?.contains("+three"));
        apply(&root, Action::Discard(repo.changes[1].clone()))?;
        assert_eq!(source(&root, &repo.files[0])?, "two\n");
        apply(&root, Action::Unstage(repo.changes[0].clone()))?;
        assert!(!Repository::load(&root)?.changes[0].staged);
        fs::write(&file, "one\n").unwrap();
        output(git(&root).args(["mv", "a [test].rs", "next.rs"]))?;
        let repo = Repository::load(&root)?;
        assert_eq!(
            repo.changes[0].old.as_ref().unwrap(),
            Path::new("a [test].rs")
        );
        fs::remove_dir_all(&root).unwrap();
        Ok(())
    }
}
