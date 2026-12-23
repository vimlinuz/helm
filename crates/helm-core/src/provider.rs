//! Each turn owns its channels. A late event cannot enter another turn's stream.
use crate::ProviderKind;
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

pub struct Prompt {
    pub provider: ProviderKind,
    pub directory: PathBuf,
    pub session: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub text: String,
}

#[derive(Debug)]
pub enum Event {
    Connected(String),
    Text(String),
    Tool {
        summary: String,
        output: String,
        failed: bool,
        exit: Option<i32>,
    },
    Approval(String, oneshot::Sender<bool>),
    Finished(Result<(), String>),
}

pub struct Turn {
    pub events: mpsc::Receiver<Event>,
    pub stop: oneshot::Sender<()>,
}

pub trait Provider {
    fn health(&self, kind: ProviderKind) -> oneshot::Receiver<Health>;
    fn start(&self, prompt: Prompt, saved: oneshot::Receiver<bool>) -> Turn;
}

#[derive(Debug)]
pub struct Health {
    pub models: Vec<Model>,
    pub version: Option<String>,
    pub status: &'static str,
    pub ready: bool,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub default: bool,
}
