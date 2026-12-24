use super::*;
use gpui_kit::component::WindowExt;
use std::{
    ffi::OsString,
    io,
    path::Path,
    process::{Command, Stdio},
};

fn launch(path: &Path, configured: Option<OsString>) -> Result<(), String> {
    if !path.is_dir() {
        return Err("Project directory is unavailable".into());
    }
    let editors = match configured {
        Some(editor) => vec![editor],
        None => ["code", "codium", "zed", "cursor"]
            .map(OsString::from)
            .to_vec(),
    };
    for editor in editors {
        let status = match Command::new(&editor)
            .arg(path)
            .stdin(Stdio::null())
            .status()
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Cannot open editor: {e}")),
            Ok(status) => status,
        };
        return if status.success() {
            Ok(())
        } else {
            Err(format!("Editor exited with {status}"))
        };
    }
    Err("No editor found. Set HELM_EDITOR to a GUI editor executable.".into())
}

impl Workspace {
    pub(super) fn open_editor(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.nav.current().project() else {
            w.push_notification("Open a project first", cx);
            return;
        };
        let path = project.path.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        // Some editors stay attached until their window closes. Reap them
        // without occupying a GPUI executor worker for that entire time.
        let worker = std::thread::Builder::new()
            .name("helm-editor".into())
            .spawn(move || {
                let _ = tx.send(launch(&path, std::env::var_os("HELM_EDITOR")));
            });
        if let Err(e) = worker {
            w.push_notification(format!("Cannot launch editor: {e}"), cx);
            return;
        }
        cx.spawn_in(w, async move |_, cx| {
            if let Ok(Err(message)) = rx.await {
                let _ = cx.update(|w, cx| w.push_notification(message, cx));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::launch;

    #[test]
    fn missing_editor_or_directory_reports_failure() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        assert!(launch(dir.path(), Some(missing.clone().into_os_string())).is_err());
        assert!(launch(&missing, None).is_err());
    }
}
