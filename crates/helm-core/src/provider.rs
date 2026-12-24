//! Each turn owns its channels. A late event cannot enter another turn's stream.
use crate::ProviderKind;
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

pub struct Prompt {
    pub read_only: bool,
    pub images: Vec<PathBuf>,
    pub provider: ProviderKind,
    pub directory: PathBuf,
    pub session: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub text: String,
}

#[derive(Debug)]
pub enum Event {
    Usage(Usage),
    Connected(String, oneshot::Sender<bool>),
    Text(String),
    Summary(String),
    Tool {
        summary: String,
        output: String,
        failed: bool,
        exit: Option<i32>,
        duration_ms: Option<u64>,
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

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub name: String,
    pub disabled: bool,
    pub context: Option<u64>,
    pub free: bool,
    pub vision: Option<bool>,
    pub details: String,
    pub id: String,
    pub efforts: Vec<String>,
    pub default: bool,
}

/// Latest cumulative session counters, never a sum of successive snapshots.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub context: Option<(u64, u64)>,
    pub cost_usd: Option<f64>,
}
