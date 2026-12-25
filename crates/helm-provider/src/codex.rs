//! Codex App Server adapter backed by its scoped protocol modules.
use super::*;

#[path = "codex/adapter.rs"]
mod implementation;
mod protocol;

pub(super) async fn run(prompt: Prompt, tx: &Events, cancel: oneshot::Receiver<()>) -> Result<()> {
    implementation::run(prompt, tx, cancel).await
}

pub(super) async fn probe() -> Result<bool> {
    implementation::probe().await
}

pub(super) async fn models() -> Result<Vec<helm_core::provider::Model>> {
    implementation::models().await
}
