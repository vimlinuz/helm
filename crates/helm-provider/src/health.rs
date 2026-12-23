use super::*;
use helm_core::provider::Health;
use std::{process::Stdio, time::Duration};
use tokio::{process::Command, time::timeout};

pub(super) async fn output(name: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(name)
        .args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("CLI check failed".into());
    }
    String::from_utf8(out.stdout).map_err(|_| "Invalid provider output".into())
}

fn configured(raw: &str) -> Result<bool> {
    let entries: Vec<serde_json::Value> =
        serde_json::from_str(raw).map_err(|_| "Invalid account list")?;
    Ok(entries.iter().any(|entry| {
        entry["connections"]
            .as_array()
            .is_some_and(|c| !c.is_empty())
    }))
}

pub(super) async fn check(kind: ProviderKind) -> Health {
    let (name, install, login) = match kind {
        ProviderKind::Codex => ("codex", "Install codex on PATH", "Run codex login"),
        ProviderKind::OpenCode => (
            "opencode",
            "Install opencode on PATH",
            "No connection · opencode auth login",
        ),
    };
    let mut health = Health {
        models: vec![],
        version: None,
        status: install,
        ready: false,
    };
    let Ok(Ok(raw)) = timeout(Duration::from_secs(5), output(name, &["--version"])).await else {
        return health;
    };
    health.version = raw
        .split_whitespace()
        .last()
        .map(|v| v.chars().take(28).collect());
    let probe = async {
        match kind {
            ProviderKind::Codex => codex::probe().await,
            ProviderKind::OpenCode => {
                let raw =
                    output(name, &["auth", "list", "--format", "json", "--standalone"]).await?;
                configured(&raw)
            }
        }
    };

    health.status = match timeout(Duration::from_secs(15), probe).await {
        Ok(Ok(true)) => {
            health.ready = true;
            "Configured"
        }
        Ok(Ok(false)) => login,
        Ok(Err(_)) => "Startup failed · check CLI configuration",
        Err(_) => "Check timed out · refresh to retry",
    };
    let discover = async {
        match kind {
            ProviderKind::Codex => codex::models().await,
            ProviderKind::OpenCode => {
                if let Ok(Ok(models)) = timeout(Duration::from_secs(7), opencode::models()).await {
                    return Ok(models);
                }
                let list = output("opencode", &["models", "--standalone"]).await?;
                Ok(list
                    .lines()
                    .map(str::trim)
                    .filter(|line| line.contains('/') && !line.contains(char::is_whitespace))
                    .map(|line| helm_core::provider::Model {
                        id: line.into(),
                        efforts: vec![],
                        default: false,
                        ..Default::default()
                    })
                    .collect())
            }
        }
    };
    if let Ok(Ok(models)) = timeout(Duration::from_secs(12), discover).await {
        health.models = models;
    }
    health
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_count_configured_connections() {
        assert!(!configured(r#"[{"connections":[]}]"#).unwrap());
        assert!(configured(r#"[{"connections":[{}]}]"#).unwrap());
        assert!(configured("invalid").is_err());
    }
}
