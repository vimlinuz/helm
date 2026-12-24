use helm_core::provider::Model;

pub(super) fn version(raw: &str) -> Option<String> {
    let candidate = raw.split_whitespace().last()?;
    let normalized = candidate.strip_prefix('v').unwrap_or(candidate);
    if normalized.len() > 28
        || !normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
    {
        return None;
    }

    let core = normalized.split(['-', '+']).next()?;
    let components: Vec<_> = core.split('.').collect();
    if components.len() < 2
        || components
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    Some(candidate.to_owned())
}

pub(super) fn configured(raw: &str) -> Option<bool> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(raw).ok()?;
    let mut has_connection = false;
    for entry in entries {
        let object = entry.as_object()?;
        if let Some(connections) = object.get("connections") {
            let connections = connections.as_array()?;
            has_connection |= !connections.is_empty();
        }
    }
    Some(has_connection)
}

pub(super) fn model_lines(raw: &str) -> Option<Vec<Model>> {
    let mut models = Vec::new();
    for line in raw.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.contains(char::is_whitespace) || line.matches('/').count() != 1 {
            continue;
        }
        let Some((provider, id)) = line.split_once('/') else {
            continue;
        };
        if provider.is_empty() || id.is_empty() || provider.starts_with('/') || id.ends_with('/') {
            continue;
        }
        models.push(Model {
            id: line.to_owned(),
            ..Default::default()
        });
    }
    (!models.is_empty()).then_some(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_versions_and_rejects_malformed_responses() {
        assert_eq!(version("codex-cli 0.177.4\n"), Some("0.177.4".into()));
        assert_eq!(version("opencode v2.5.1"), Some("v2.5.1".into()));
        assert_eq!(
            version("opencode 1.2.3-beta.1+build.2"),
            Some("1.2.3-beta.1+build.2".into())
        );
        for malformed in [
            "",
            "Codex CLI",
            "version unknown",
            "v1",
            "1..2",
            "1.2.3-bad value",
            "1.2.3/extra",
            "1.2.3.4.5.6.7.8.9.0.1.2.3.4.5.6.7.8.9.0.1.2.3.4.5.6.7.8.9",
        ] {
            assert_eq!(version(malformed), None, "{malformed:?}");
        }
    }

    #[test]
    fn distinguishes_empty_and_malformed_auth_lists() {
        assert_eq!(configured("[]"), Some(false));
        assert_eq!(configured(r#"[{"connections":[]}]"#), Some(false));
        assert_eq!(configured(r#"[{"connections":[{}]}]"#), Some(true));
        assert!(configured("{\"account\":{\"email\":\"private\"}} ").is_none());
        assert!(configured(r#"[{"connections":"malformed"}]"#).is_none());
        assert!(configured("not json").is_none());
    }

    #[test]
    fn rejects_empty_or_malformed_model_catalogs() {
        assert!(model_lines("").is_none());
        assert!(model_lines("provider/\n/identifier\nnot a model").is_none());
        assert_eq!(
            model_lines("vendor/model-a\ninvalid\nvendor/model-b")
                .unwrap()
                .len(),
            2
        );
    }
}
