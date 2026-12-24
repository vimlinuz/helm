//! Shared syntax highlighting for the review panel and Markdown code fences.
use gpui_kit::component::{
    diff::DiffFile,
    highlighter::{GrammarConfig, HighlightTheme, LanguageRegistry, ThemeStyle},
};

pub fn register_languages() {
    LanguageRegistry::singleton().register(
        "nix",
        &GrammarConfig::new(
            "nix",
            tree_sitter_nix::LANGUAGE.into(),
            vec!["bash".into()],
            tree_sitter_nix::HIGHLIGHTS_QUERY,
            tree_sitter_nix::INJECTIONS_QUERY,
            "",
        ),
    );
}

pub fn detect_language(file: DiffFile) -> DiffFile {
    // GPUI Kit detects its bundled languages separately for each side.
    if file.path().ends_with(".nix") {
        file.with_language("nix")
    } else {
        file
    }
}

pub fn apply_palette(theme: &mut HighlightTheme, light: bool) {
    // ThemeStyle exposes its colors through the theme JSON format.
    let token = |dark: &str, bright: &str| -> Option<ThemeStyle> {
        let color = if light { bright } else { dark };
        Some(
            serde_json::from_value(serde_json::json!({"color": color}))
                .expect("valid Helm syntax color"),
        )
    };
    let syntax = &mut theme.style.syntax;
    syntax.keyword = token("#c678dd", "#84379b");
    syntax.preproc = syntax.keyword;
    syntax.function = token("#7cb7f0", "#155fa5");
    syntax.title = syntax.function;
    syntax.property = syntax.function;
    syntax.string = token("#9dca85", "#216936");
    syntax.string_escape = token("#6bc2cc", "#006771");
    syntax.number = token("#d9a86e", "#924909");
    syntax.boolean = syntax.number;
    syntax.constant = syntax.number;
    syntax.type_ = token("#e0c27a", "#815400");
    syntax.constructor = syntax.type_;
    syntax.enum_ = syntax.type_;
    syntax.attribute = syntax.type_;
    syntax.variable = token("#e38995", "#a32942");
    syntax.tag = syntax.variable;
    syntax.variable_special = token("#86c7ff", "#155fa5");
    syntax.comment = token("#8b96a5", "#566574");
    syntax.comment_doc = syntax.comment;
    syntax.operator = token("#6bc2cc", "#006771");
    syntax.label = syntax.operator;
    syntax.punctuation = token("#a2aab7", "#4b5a6a");
    syntax.punctuation_bracket = syntax.punctuation;
    syntax.punctuation_delimiter = syntax.punctuation;
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::{Rope, highlighter::SyntaxHighlighter};

    #[test]
    fn preview_languages_have_working_grammars() {
        register_languages();
        for ext in [
            "rs", "c", "cpp", "zig", "go", "js", "ts", "tsx", "html", "css", "py", "sh", "lua",
            "json", "toml", "yaml", "md", "sql", "nix",
        ] {
            let file = detect_language(DiffFile::unchanged(format!("example.{ext}"), ""));
            let lang = file.language();
            assert_ne!(lang, "text", "{ext}");
            assert_eq!(SyntaxHighlighter::new(&lang).language(), &lang, "{ext}");
        }
        assert_eq!(
            detect_language(DiffFile::unchanged("unknown.xyz", "")).language(),
            "text"
        );
    }

    #[test]
    fn rust_and_nix_keywords_follow_the_theme() {
        register_languages();
        for (lang, code) in [
            ("rust", "let value = 42;"),
            ("nix", "let value = 42; in value"),
        ] {
            let mut parser = SyntaxHighlighter::new(lang);
            parser.update(None, &Rope::from_str(code), None);
            for light in [false, true] {
                let mut theme = if light {
                    HighlightTheme::default_light()
                } else {
                    HighlightTheme::default_dark()
                };
                apply_palette(std::sync::Arc::make_mut(&mut theme), light);
                let expected = gpui_kit::rgb(if light { 0x84379b } else { 0xc678dd }).into();
                assert!(
                    parser
                        .styles(&(0..code.len()), theme.as_ref())
                        .iter()
                        .any(|(range, style)| range == &(0..3) && style.color == Some(expected)),
                    "{lang} light={light}"
                );
            }
        }
    }
}
