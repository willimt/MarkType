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
