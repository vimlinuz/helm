//! Shared domain types and orchestration for Helm.

/// The agent selected for a conversation.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Codex,
    OpenCode,
}

pub mod git;
pub mod navigation;
pub mod provider;

/// Ordered transcript entries. Tool output is inert plain text.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    User {
        #[serde(default)]
        tokens: Option<provider::TurnTokens>,
        detail: String,
        text: String,
    },
    Assistant {
        detail: String,
        markdown: String,
    },
    Summary(String),
    Tool {
        summary: String,
        detail: String,
        output: String,
        #[serde(default)]
        failed: bool,
        exit_code: Option<i32>,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Session {
    #[serde(default)]
    pub zoom_steps: i8,
    #[serde(default)]
    pub font_delta: i8,
    #[serde(default)]
    pub picker: ModelPreferences,
    #[serde(default)]
    pub light: bool,
    /// An explicitly saved empty string delegates model selection to OpenCode.
    #[serde(default = "default_opencode_model")]
    pub opencode_model: String,
    pub spaces: Vec<navigation::Workspace>,
    pub active: usize,
    pub show_times: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
#[serde(default)]
pub struct ModelPreferences {
    pub favorites: Vec<(ProviderKind, String)>,
    pub recent: Vec<(ProviderKind, String, std::time::SystemTime)>,
    pub codex_model: String,
    pub prefer_opencode: bool,
    pub remember: bool,
    pub hide_free: bool,
    pub hide_context: bool,
    pub show_disabled: bool,
    pub codex_effort: Option<String>,
}

fn default_opencode_model() -> String {
    "opencode/big-pickle".into()
}

impl Default for Session {
    fn default() -> Self {
        Self {
            spaces: vec![navigation::Workspace::new("Local".into())],
            active: 0,
            show_times: true,
            font_delta: 0,
            zoom_steps: 0,
            light: false,
            picker: Default::default(),
            opencode_model: default_opencode_model(),
        }
    }
}

/// Queue a complete snapshot without waiting for disk I/O.
pub trait SessionStore {
    fn save(&self, session: Session);
    fn checkpoint(&self, session: Session) -> tokio::sync::oneshot::Receiver<bool>;
    fn failed(&self) -> bool;
}
