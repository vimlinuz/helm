use std::{
    collections::HashSet,
    env,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use gpui_kit::{App, SharedString, component::input::SpellChecker};
use spellbook::Dictionary;

static DICTIONARY: OnceLock<Option<Arc<Dictionary>>> = OnceLock::new();
static LEARNED_WORDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

pub(super) struct HelmSpellChecker {
    dictionary: Option<Arc<Dictionary>>,
}

impl HelmSpellChecker {
    pub(super) fn new() -> Self {
        let dictionary = DICTIONARY.get_or_init(load_dictionary).as_ref().cloned();

        Self { dictionary }
    }
}

impl SpellChecker for HelmSpellChecker {
    fn misspelled_words(&self, text: &str, _: &App) -> Vec<Range<usize>> {
        let Some(dictionary) = &self.dictionary else {
            return Vec::new();
        };
        let learned = LEARNED_WORDS
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        misspelled_ranges(text, dictionary, &learned)
    }

    fn guesses(&self, word: &str, _: &App) -> Vec<SharedString> {
        let Some(dictionary) = &self.dictionary else {
            return Vec::new();
        };
        let mut guesses = Vec::new();
        dictionary.suggest(word, &mut guesses);
        guesses
            .into_iter()
            .take(5)
            .map(SharedString::from)
            .collect()
    }

    fn learn(&self, word: &str, _: &mut App) {
        LEARNED_WORDS
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(word.to_lowercase());
    }
}

fn load_dictionary() -> Option<Arc<Dictionary>> {
    let mut directories = Vec::new();
    if let Some(directory) = env::var_os("HELM_SPELL_DICT_DIR") {
        directories.push(PathBuf::from(directory));
    }
    directories.extend([
        PathBuf::from("/usr/share/hunspell"),
        PathBuf::from("/usr/share/myspell"),
        PathBuf::from("/usr/share/myspell/dicts"),
    ]);

    let language = env::var("LC_ALL")
        .or_else(|_| env::var("LC_MESSAGES"))
        .or_else(|_| env::var("LANG"))
        .unwrap_or_else(|_| "en_US".to_owned());
    let language = language
        .split(['.', '@'])
        .next()
        .unwrap_or("en_US")
        .replace('-', "_");
    let mut names = vec![language];
    if !names.iter().any(|name| name == "en_US") {
        names.push("en_US".to_owned());
    }

    for directory in directories {
        for name in &names {
            if let Some(dictionary) = read_dictionary(&directory, name) {
                return Some(Arc::new(dictionary));
            }
        }
    }

    eprintln!(
        "Helm spell checking is unavailable: no Hunspell dictionary was found. Set HELM_SPELL_DICT_DIR to a directory containing the locale's .aff and .dic files."
    );
    None
}

fn read_dictionary(directory: &Path, name: &str) -> Option<Dictionary> {
    let aff = std::fs::read_to_string(directory.join(format!("{name}.aff"))).ok()?;
    let dic = std::fs::read_to_string(directory.join(format!("{name}.dic"))).ok()?;
    Dictionary::new(&aff, &dic).ok()
}

fn misspelled_ranges(
    text: &str,
    dictionary: &Dictionary,
    learned: &HashSet<String>,
) -> Vec<Range<usize>> {
    word_ranges(text)
        .into_iter()
        .filter(|range| {
            let word = &text[range.clone()];
            is_spellcheck_candidate(word)
                && !is_product_word(word)
                && !learned.contains(&word.to_lowercase())
                && !dictionary.check(word)
        })
        .collect()
}

fn word_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = None;
    let mut chars = text.char_indices().peekable();

    while let Some((offset, character)) = chars.next() {
        if character.is_alphanumeric() || character == '_' {
            start.get_or_insert(offset);
        } else if is_apostrophe(character)
            && start.is_some()
            && chars.peek().is_some_and(|(_, next)| next.is_alphabetic())
        {
            continue;
        } else if let Some(start) = start.take() {
            ranges.push(start..offset);
        }
    }

    if let Some(start) = start {
        ranges.push(start..text.len());
    }
    ranges
}

fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '\u{2019}')
}

fn is_spellcheck_candidate(word: &str) -> bool {
    let mut letters = word.chars().filter(|character| character.is_alphabetic());
    let Some(first) = letters.next() else {
        return false;
    };
    let remaining: Vec<_> = letters.collect();

    !word.contains('_')
        && !word.chars().any(|character| character.is_numeric())
        && !remaining.is_empty()
        && !(first.is_uppercase() && remaining.iter().any(|character| character.is_uppercase()))
        && !remaining
            .iter()
            .skip(1)
            .any(|character| character.is_uppercase())
}

fn is_product_word(word: &str) -> bool {
    [
        "codex", "github", "git", "gpui", "helm", "nix", "opencode", "rust", "sqlite", "tokio",
    ]
    .iter()
    .any(|known| word.eq_ignore_ascii_case(known))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::Path};

    use spellbook::Dictionary;

    use super::{is_spellcheck_candidate, misspelled_ranges, word_ranges};

    #[test]
    fn finds_words_with_utf8_byte_ranges_and_contractions() {
        let text = "Café isn't speling.";
        let ranges = word_ranges(text);
        let words = ranges
            .iter()
            .map(|range| &text[range.clone()])
            .collect::<Vec<_>>();

        assert_eq!(words, ["Café", "isn't", "speling"]);
        assert_eq!(&text[ranges[0].clone()], "Café");
    }

    #[test]
    fn loads_the_configured_hunspell_dictionary() {
        let Some(directory) = std::env::var_os("HELM_SPELL_DICT_DIR") else {
            return;
        };
        let dictionary = super::read_dictionary(Path::new(&directory), "en_US")
            .expect("the configured en_US Hunspell dictionary should load");

        assert!(dictionary.check("hello"));
        assert!(!dictionary.check("speling"));
    }

    #[test]
    fn flags_unknown_words_and_respects_learned_words() {
        let dictionary = Dictionary::new("SET UTF-8\n", "2\nhello\nworld\n").unwrap();
        let text = "hello wurld";

        let misspelled = misspelled_ranges(text, &dictionary, &HashSet::new());
        assert_eq!(misspelled.len(), 1);
        assert_eq!(misspelled[0], 6..11);

        let learned = HashSet::from(["wurld".to_owned()]);
        assert!(misspelled_ranges(text, &dictionary, &learned).is_empty());
    }

    #[test]
    fn skips_code_like_and_acronym_tokens() {
        assert!(!is_spellcheck_candidate("OpenCode"));
        assert!(!is_spellcheck_candidate("GPUI"));
        assert!(!is_spellcheck_candidate("file_name"));
        assert!(!is_spellcheck_candidate("value42"));
        assert!(is_spellcheck_candidate("speling"));
    }
}
