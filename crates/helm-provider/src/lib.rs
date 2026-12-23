//! Agent integrations for Helm.

use helm_core::ProviderKind;

/// Local executable used to launch each provider.
pub fn executable(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Codex => "codex",
        ProviderKind::OpenCode => "opencode",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_providers_to_linux_executables() {
        assert_eq!(executable(ProviderKind::Codex), "codex");
        assert_eq!(executable(ProviderKind::OpenCode), "opencode");
    }
}
