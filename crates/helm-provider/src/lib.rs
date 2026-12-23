//! One task and one private event stream per active turn.
use helm_core::{
    ProviderKind,
    provider::{Event, Prompt, Provider, Turn},
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot},
};

pub struct Agents(Runtime);

impl Agents {
    pub fn new() -> std::io::Result<Self> {
        Runtime::new().map(Self)
    }
}

type Events = mpsc::Sender<Event>;
type Result<T> = std::result::Result<T, String>;

impl Provider for Agents {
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

async fn dispatch(prompt: Prompt, _events: &Events, _cancel: oneshot::Receiver<()>) -> Result<()> {
    match prompt.provider {
        ProviderKind::Codex | ProviderKind::OpenCode => Err("Provider unavailable".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn prompt() -> Prompt {
        Prompt {
            provider: ProviderKind::Codex,
            directory: "/".into(),
            session: None,
            model: None,
            effort: "medium".into(),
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
