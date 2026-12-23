//! Shared domain types and orchestration for Helm.

/// The agent selected for a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Codex,
    OpenCode,
}

pub mod git;
pub mod navigation;

/// Ordered transcript entries. Tool output is inert plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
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
