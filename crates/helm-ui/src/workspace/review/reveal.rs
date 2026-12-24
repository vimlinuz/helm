use super::*;
use gpui_kit::component::WindowExt;
use std::{path::Path, process::Command, time::Duration};
use url::Url;

async fn show_item(uri: &str) -> zbus::Result<()> {
    let bus = zbus::connection::Builder::session()?
        .method_timeout(Duration::from_secs(3))
        .build()
        .await?;
    bus.call_method(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        Some("org.freedesktop.FileManager1"),
        "ShowItems",
        &(vec![uri], ""),
    )
    .await?;
    Ok(())
}

fn containing_folder(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| p.is_dir())
}

async fn reveal(path: PathBuf) -> bool {
    if path.symlink_metadata().is_ok()
        && let Ok(uri) = Url::from_file_path(&path)
        && show_item(uri.as_str()).await.is_ok()
    {
        return true;
    }
    // Deleted files and desktops without FileManager1 can still open a folder.
    containing_folder(&path).is_some_and(|folder| {
        Command::new("xdg-open")
            .arg(folder)
            .status()
            .is_ok_and(|s| s.success())
    })
}

pub(super) fn button(path: PathBuf, cx: &Context<Review>) -> Button {
    Button::new("reveal-file")
        .compact()
        .ghost()
        .icon(IconName::FolderOpen)
        .tooltip("Reveal in file manager")
        .on_click(cx.listener(move |_, _, w, cx| {
            let task = cx.background_executor().spawn(reveal(path.clone()));
            cx.spawn_in(w, async move |_, cx| {
                if !task.await {
                    let _ = cx
                        .update(|w, cx| w.push_notification("Could not open the file manager", cx));
                }
            })
            .detach();
        }))
}

#[cfg(test)]
mod tests {
    use super::containing_folder;
    #[test]
    fn deleted_subtree_falls_back_to_existing_folder() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            containing_folder(&root.path().join("gone/file")),
            Some(root.path())
        );
    }
}
