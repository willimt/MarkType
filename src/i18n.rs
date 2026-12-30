//! Localization helper powered by `rust-i18n`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiLanguage {
    #[default]
    ZhCn,
    En,
}

impl UiLanguage {
    pub fn locale_code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::En => "en",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::En => "English",
        }
    }

    pub fn is_english(self) -> bool {
        matches!(self, Self::En)
    }
}

pub fn set_language(lang: UiLanguage) {
    rust_i18n::set_locale(lang.locale_code());
}

pub fn tr(lang: UiLanguage, key: &str) -> String {
    rust_i18n::t!(key, locale = lang.locale_code()).to_string()
}

pub fn tr_name(lang: UiLanguage, key: &str, name: &str) -> String {
    rust_i18n::t!(key, locale = lang.locale_code(), name = name).to_string()
}

pub fn tr_count(lang: UiLanguage, key: &str, count: usize) -> String {
    rust_i18n::t!(key, locale = lang.locale_code(), count = count).to_string()
}

/// Inline English labels in the workbench also use irregular plurals ("matches").
#[cfg(any(feature = "desktop", test))]
pub(crate) fn en_count(count: usize, one: &str, many: &str) -> String {
    let noun = if count == 1 { one } else { many };
    format!("{count} {noun}")
}

#[cfg(any(feature = "desktop", test))]
pub(crate) fn word_count(lang: UiLanguage, count: usize) -> String {
    if count == 1 {
        tr(lang, "chrome.one_word")
    } else {
        tr_count(lang, "chrome.word_count", count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_counts_distinguish_one_from_zero_and_many() {
        assert_eq!(en_count(1, "match", "matches"), "1 match");
        assert_eq!(en_count(2, "match", "matches"), "2 matches");
        assert_eq!(en_count(0, "item", "items"), "0 items");
        assert_eq!(word_count(UiLanguage::En, 1), "1 word");
        assert_eq!(word_count(UiLanguage::En, 0), "0 words");
        assert_eq!(word_count(UiLanguage::En, 250), "250 words");
        assert_eq!(word_count(UiLanguage::ZhCn, 1), "1 字");
        assert_eq!(word_count(UiLanguage::ZhCn, 250), "250 字");
    }
}
