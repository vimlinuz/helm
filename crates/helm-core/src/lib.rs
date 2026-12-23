//! Shared domain types and orchestration for Helm.

/// The agent selected for a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Codex,
    OpenCode,
}

pub mod navigation;
