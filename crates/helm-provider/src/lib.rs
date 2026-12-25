//! One task and one private event stream per active turn.
use helm_core::{
    ProviderKind,
    provider::{Event, PermissionMode, Prompt, Provider, Turn},
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot},
};

mod codex;
mod health;
mod opencode;

pub struct Agents(Runtime);

impl Agents {
    pub fn new() -> std::io::Result<Self> {
        Runtime::new().map(Self)
    }
}

type Events = mpsc::Sender<Event>;
type Result<T> = std::result::Result<T, String>;

impl Provider for Agents {
    fn health(&self, kind: ProviderKind) -> oneshot::Receiver<helm_core::provider::Health> {
        let (tx, rx) = oneshot::channel();
        self.0.spawn(async move {
            let _ = tx.send(health::check(kind).await);
        });
        rx
    }
    fn start(&self, prompt: Prompt, saved: oneshot::Receiver<bool>) -> Turn {
        let (tx, events) = mpsc::channel(128);
        let (stop, mut cancel) = oneshot::channel();
        self.0.spawn(async move {
            let result = tokio::select! {
                biased;
                _ = &mut cancel => Err("Stopped before dispatch.".into()),
                receipt = saved => {
                    if receipt != Ok(true) {
                        Err("Unable to save this prompt. Nothing was sent.".into())
                    } else {
                        dispatch(prompt, &tx, cancel).await
                    }
                }
            };
            let _ = tx.send(Event::Finished(result)).await;
        });
        Turn { events, stop }
    }
}

async fn dispatch(prompt: Prompt, events: &Events, cancel: oneshot::Receiver<()>) -> Result<()> {
    match prompt.provider {
        ProviderKind::Codex => codex::run(prompt, events, cancel).await,
        ProviderKind::OpenCode => opencode::run(prompt, events, cancel).await,
    }
}

async fn emit(tx: &Events, event: Event) -> Result<()> {
    tx.send(event).await.map_err(|_| "Window closed".to_owned())
}

// Do not let a newly created provider session execute a prompt until its ID
// is durable. Losing the receiver also closes this gate.
async fn connected(tx: &Events, id: String) -> Result<()> {
    let (ack, receipt) = oneshot::channel();
    emit(tx, Event::Connected(id, ack)).await?;
    if receipt.await != Ok(true) {
        return Err("Could not save the provider session. No prompt was sent.".into());
    }
    Ok(())
}

async fn approve(tx: &Events, description: String) -> Result<bool> {
    let (decision, answer) = oneshot::channel();
    emit(tx, Event::Approval(description, decision)).await?;
    Ok(answer.await.unwrap_or(false))
}

fn field<'a>(value: &'a serde_json::Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("Missing provider field {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn prompt() -> Prompt {
        Prompt {
            permissions: Default::default(),
            images: vec![],
            provider: ProviderKind::Codex,
            directory: "/".into(),
            session: None,
            model: None,
            effort: Some("medium".into()),
            text: "test".into(),
        }
    }
    #[test]
    fn save_failure_and_stop_prevent_dispatch() {
        let agents = Agents::new().unwrap();
        let (tx, rx) = oneshot::channel();
        let mut first = agents.start(prompt(), rx);
        let (_tx, rx) = oneshot::channel();
        let mut second = agents.start(prompt(), rx);
        second.stop.send(()).unwrap();
        tx.send(false).unwrap();
        assert!(
            matches!(first.events.blocking_recv(),Some(Event::Finished(Err(e))) if e.contains("save"))
        );
        assert!(
            matches!(second.events.blocking_recv(),Some(Event::Finished(Err(e))) if e.contains("Stopped"))
        );
    }
}
