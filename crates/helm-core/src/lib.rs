//! Shared domain types and orchestration for Helm.

/// The agent selected for a conversation.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Codex,
    OpenCode,
}

pub mod git;
pub mod navigation;

/// Ordered transcript entries. Tool output is inert plain text.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    User {
        detail: String,
        text: String,
    },
    Assistant {
        detail: String,
        markdown: String,
    },
    Tool {
        summary: String,
        detail: String,
        output: String,
        exit_code: Option<i32>,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Session {
    pub spaces: Vec<navigation::Workspace>,
    pub active: usize,
    pub show_times: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            spaces: vec![navigation::Workspace::new("Local".into())],
            active: 0,
            show_times: true,
        }
    }
}

/// Queue a complete snapshot without waiting for disk I/O.
pub trait SessionStore {
    fn save(&self, session: Session);
    fn failed(&self) -> bool;
}
