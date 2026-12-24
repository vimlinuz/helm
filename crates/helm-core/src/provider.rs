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

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnTokens {
    pub input: u64,
    pub output: u64,
}

impl Usage {
    pub fn tokens_since(&self, start: &Self) -> Option<TurnTokens> {
        Some(TurnTokens {
            input: self.input.checked_sub(start.input)?,
            output: self.output.checked_sub(start.output)?,
        })
    }
}

#[test]
fn snapshots_use_the_same_start_and_skip_counter_resets() {
    let start = Usage {
        input: 100,
        output: 8,
        ..Usage::default()
    };
    let mut current = Usage {
        input: 107,
        output: 9,
        ..Usage::default()
    };
    assert_eq!(
        current.tokens_since(&start),
        Some(TurnTokens {
            input: 7,
            output: 1
        })
    );
    current.output = 12;
    assert_eq!(current.tokens_since(&start).unwrap().output, 4);
    assert_eq!(start.tokens_since(&current), None);
}
