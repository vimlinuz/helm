use std::{process::Stdio, time::Duration};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    time::timeout,
};

const MAX_OUTPUT: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CommandError {
    Missing,
    TimedOut,
    Failed,
    OutputTooLarge,
    InvalidUtf8,
}

pub(super) async fn output(
    name: &str,
    args: &[&str],
    limit: Duration,
) -> Result<String, CommandError> {
    let mut child = Command::new(name)
        .args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CommandError::Missing
            } else {
                CommandError::Failed
            }
        })?;

    let result = timeout(limit, collect(&mut child)).await;
    match result {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(error)) => {
            terminate(&mut child).await;
            Err(error)
        }
        Err(_) => {
            terminate(&mut child).await;
            Err(CommandError::TimedOut)
        }
    }
}

async fn collect(child: &mut Child) -> Result<String, CommandError> {
    let stdout = child.stdout.take().ok_or(CommandError::Failed)?;
    let mut bytes = Vec::new();
    stdout
        .take(MAX_OUTPUT as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| CommandError::Failed)?;
    if bytes.len() > MAX_OUTPUT {
        terminate(child).await;
        return Err(CommandError::OutputTooLarge);
    }
    let status = child.wait().await.map_err(|_| CommandError::Failed)?;
    if !status.success() {
        return Err(CommandError::Failed);
    }
    String::from_utf8(bytes).map_err(|_| CommandError::InvalidUtf8)
}

async fn terminate(child: &mut Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    use tempfile::TempDir;

    fn write_executable(dir: &TempDir, script: &str) -> String {
        let path = dir.path().join("fake-provider");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn executable(script: &str) -> (TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = write_executable(&dir, script);
        (dir, path)
    }

    #[tokio::test]
    async fn collects_success_and_sanitizes_command_failures() {
        let (_dir, path) = executable("printf 'version 1.2.3'");
        assert_eq!(
            output(&path, &[], Duration::from_secs(1)).await,
            Ok("version 1.2.3".into())
        );

        let (_dir, path) = executable("echo secret-account-data >&2; exit 17");
        assert_eq!(
            output(&path, &[], Duration::from_secs(1)).await,
            Err(CommandError::Failed)
        );

        assert_eq!(
            output("/no/such/provider-cli", &[], Duration::from_secs(1)).await,
            Err(CommandError::Missing)
        );
    }

    #[tokio::test]
    async fn enforces_timeout_output_limit_and_reaps_children() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("pid");
        let path = write_executable(
            &dir,
            &format!("echo $$ > {}; exec sleep 5", marker.display()),
        );
        let started = tokio::time::Instant::now();
        assert_eq!(
            output(&path, &[], Duration::from_millis(400)).await,
            Err(CommandError::TimedOut)
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        let pid = fs::read_to_string(dir.path().join("pid")).unwrap();
        assert!(!std::path::Path::new(&format!("/proc/{}", pid.trim())).exists());

        let (_dir, path) = executable("yes x | head -c 1100000");
        assert_eq!(
            output(&path, &[], Duration::from_secs(3)).await,
            Err(CommandError::OutputTooLarge)
        );
    }
}
