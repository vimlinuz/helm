use super::*;
use helm_core::provider::{Health, Model};
use std::time::Duration;
use tokio::time::timeout;

mod command;
mod parse;

use command::{CommandError, output};
use parse::{configured, model_lines, version};

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(12);
const OPENCODE_API_TIMEOUT: Duration = Duration::from_secs(7);

pub(super) async fn check(kind: ProviderKind) -> Health {
    let (name, install, login) = match kind {
        ProviderKind::Codex => (
            "codex",
            "Codex CLI not found on PATH · install Codex",
            "Not authenticated · run codex login",
        ),
        ProviderKind::OpenCode => (
            "opencode",
            "OpenCode CLI not found on PATH · install OpenCode",
            "Not authenticated · run opencode auth login",
        ),
    };
    let mut health = Health {
        models: vec![],
        version: None,
        status: install,
        ready: false,
    };

    let raw = match output(name, &["--version"], VERSION_TIMEOUT).await {
        Ok(raw) => raw,
        Err(CommandError::Missing) => return health,
        Err(CommandError::TimedOut) => {
            health.status = "Version check timed out · check the CLI installation";
            return health;
        }
        Err(CommandError::OutputTooLarge | CommandError::InvalidUtf8) => {
            health.status = "Invalid version response · update or reinstall the CLI";
            return health;
        }
        Err(CommandError::Failed) => {
            health.status = "Version check failed · check the CLI installation";
            return health;
        }
    };
    health.version = version(&raw);
    if health.version.is_none() {
        health.status = "Unsupported version response · update or reinstall the CLI";
        return health;
    }

    let authenticated = match timeout(AUTH_TIMEOUT, async {
        match kind {
            ProviderKind::Codex => codex::probe().await,
            ProviderKind::OpenCode => {
                let raw = output(
                    name,
                    &["auth", "list", "--format", "json", "--standalone"],
                    AUTH_TIMEOUT,
                )
                .await
                .map_err(|_| "authentication check failed")?;
                configured(&raw).ok_or_else(|| "invalid authentication response".to_owned())
            }
        }
    })
    .await
    {
        Ok(Ok(authenticated)) => authenticated,
        Ok(Err(_)) => {
            health.status = match kind {
                ProviderKind::Codex => {
                    "Could not verify Codex authentication · run codex login and retry"
                }
                ProviderKind::OpenCode => {
                    "Could not verify OpenCode authentication · check opencode auth login"
                }
            };
            return health;
        }
        Err(_) => {
            health.status = "Authentication check timed out · check provider setup and retry";
            return health;
        }
    };
    if !authenticated {
        health.status = login;
        return health;
    }

    health.ready = true;
    match timeout(DISCOVERY_TIMEOUT, discover(kind)).await {
        Ok(Ok(models)) if !models.is_empty() => {
            health.models = models;
            health.status = "Configured";
        }
        Ok(Ok(_)) => {
            health.status = "Connected · no models available; check provider model configuration";
        }
        Ok(Err(DiscoveryError::TimedOut)) | Err(_) => {
            health.status = "Connected · model discovery timed out; refresh to retry";
        }
        Ok(Err(DiscoveryError::Unavailable)) => {
            health.status = "Connected · model list unavailable; check provider configuration";
        }
        Ok(Err(DiscoveryError::Invalid)) => {
            health.status =
                "Connected · invalid model list; update the CLI or check provider configuration";
        }
    }
    health
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiscoveryError {
    TimedOut,
    Unavailable,
    Invalid,
}

async fn discover(kind: ProviderKind) -> std::result::Result<Vec<Model>, DiscoveryError> {
    match kind {
        ProviderKind::Codex => codex::models()
            .await
            .map_err(|_| DiscoveryError::Unavailable),
        ProviderKind::OpenCode => {
            match timeout(OPENCODE_API_TIMEOUT, opencode::models()).await {
                Ok(Ok(models)) if !models.is_empty() => return Ok(models),
                Ok(Err(_)) | Ok(Ok(_)) => {}
                Err(_) => {}
            }
            let raw = output(
                "opencode",
                &["models", "--standalone"],
                OPENCODE_API_TIMEOUT,
            )
            .await
            .map_err(|error| match error {
                CommandError::TimedOut => DiscoveryError::TimedOut,
                CommandError::OutputTooLarge | CommandError::InvalidUtf8 => DiscoveryError::Invalid,
                CommandError::Missing | CommandError::Failed => DiscoveryError::Unavailable,
            })?;
            model_lines(&raw).ok_or(DiscoveryError::Invalid)
        }
    }
}
