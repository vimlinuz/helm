use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub directory: PathBuf,
    pub branch: String,
    pub head: String,
}

fn root(project: &Path) -> Result<PathBuf> {
    let raw = output(git(project).args(["rev-parse", "--show-toplevel"]))?;
    Ok(path(raw.strip_suffix(b"\n").unwrap_or(&raw)))
}

/// The first entry is always the target checkout, even for a linked worktree.
pub fn list(project: &Path) -> Result<Vec<Tree>> {
    let here = root(project)?;
    let bytes = output(git(&here).args(["worktree", "list", "--porcelain", "-z"]))?;
    let mut trees: Vec<Tree> = vec![];
    for record in bytes.split(|b| *b == 0) {
        if let Some(dir) = record.strip_prefix(b"worktree ") {
            trees.push(Tree {
                directory: path(dir),
                branch: String::new(),
                head: String::new(),
            });
        } else if let Some(tree) = trees.last_mut() {
            if let Some(branch) = record.strip_prefix(b"branch refs/heads/") {
                tree.branch = String::from_utf8_lossy(branch).into_owned();
            } else if let Some(head) = record.strip_prefix(b"HEAD ") {
                tree.head = String::from_utf8_lossy(head).into_owned();
            }
        }
    }
    let index = trees
        .iter()
        .position(|t| t.directory == here)
        .ok_or("Checkout not found")?;
    trees.swap(0, index);
    Ok(trees)
}

pub fn create(project: &Path, branch: &str) -> Result<PathBuf> {
    let here = root(project)?;
    if branch.is_empty() || branch.starts_with('-') || branch.contains("@{") {
        return Err("Enter a new branch name.".into());
    }
    output(git(&here).args(["check-ref-format", "--branch", branch]))?;
    let mut name = here.file_name().ok_or("No parent directory")?.to_owned();
    name.push("-");
    name.push(branch.replace('/', "-"));
    let directory = here.with_file_name(name);
    if directory.exists() {
        return Err("The sibling directory already exists.".into());
    }
    output(
        git(&here)
            .args(["worktree", "add", "-b", branch])
            .arg(&directory)
            .arg("HEAD"),
    )?;
    Ok(directory)
}

pub fn merge(target: &Tree, source: &Tree) -> Result<()> {
    let current = list(&target.directory)?;
    if current.first() != Some(target)
        || !current.contains(source)
        || target.branch.is_empty()
        || source == target
    {
        return Err("Checkout changed. Reopen Trees and review the branches.".into());
    }
    for tree in [target, source] {
        if !output(git(&tree.directory).args([
            "status",
            "--porcelain",
            "--untracked-files=normal",
        ]))?
        .is_empty()
        {
            return Err("Commit or stash changes in both worktrees first.".into());
        }
    }
    output(git(&target.directory).args([
        "merge",
        "--ff-only",
        "--no-overwrite-ignore",
        "--",
        &source.head,
    ]))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_only_clean_unchanged_checkouts() -> Result<()> {
        let temp = std::env::temp_dir().join(format!("helm-trees-{}", std::process::id()));
        let base = temp.join("my repo");
        fs::create_dir_all(&base).unwrap();
        output(git(&base).args(["init", "-b", "main"]))?;
        let commit = |dir: &Path| {
            output(git(dir).args([
                "-c",
                "user.name=Helm",
                "-c",
                "user.email=helm@example.com",
                "commit",
                "--allow-empty",
                "-m",
                "test",
            ]))
        };
        commit(&base)?;
        assert!(create(&base, "../bad").is_err());
        let dir = create(&base, "feat/test")?;
        let old = list(&base)?;
        assert_eq!(list(&dir)?[0].branch, "feat/test");
        commit(&dir)?;
        assert!(merge(&old[0], &old[1]).is_err());
        let trees = list(&base)?;
        fs::write(base.join("dirty"), b"test").unwrap();
        assert!(merge(&trees[0], &trees[1]).is_err());
        fs::remove_file(base.join("dirty")).unwrap();
        merge(&trees[0], &trees[1])?;
        assert_eq!(list(&base)?[0].head, trees[1].head);
        fs::remove_dir_all(temp).unwrap();
        Ok(())
    }
}
