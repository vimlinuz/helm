use std::{env, fs::DirBuilder, os::unix::fs::DirBuilderExt, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/share")))
        .ok_or("No data directory for Helm")?
        .join("helm");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&data)?;
    let (session, store) = helm_db::Store::open(&data.join("session.sqlite3"))?;
    helm_ui::run(
        session,
        Box::new(store),
        Box::new(helm_provider::Agents::new()?),
    );
    Ok(())
}
