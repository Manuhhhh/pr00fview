//! The GPUI thread owns the app language. Workers prepare both summaries and
//! never depend on the language that was active when a task started.
use std::cell::Cell;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Language {
    #[default]
    Spanish,
    English,
}

thread_local! {
    static CURRENT: Cell<Language> = const { Cell::new(Language::Spanish) };
}

impl Language {
    pub fn from_code(code: &str) -> Self {
        match code.trim() {
            "en" => Self::English,
            _ => Self::Spanish,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Spanish => "es",
        }
    }

    pub fn current() -> Self {
        CURRENT.get()
    }

    pub fn select(self) {
        CURRENT.set(self);
    }

    pub fn pick<'a>(self, es: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Spanish => es,
            Self::English => en,
        }
    }
}

pub fn tr<'a>(es: &'a str, en: &'a str) -> &'a str {
    Language::current().pick(es, en)
}

// Each branch is checked as a format string, including its named arguments.
macro_rules! localize {
    ($es:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $crate::language::Language::current() {
            $crate::language::Language::Spanish => format!($es $(, $arg)*),
            $crate::language::Language::English => format!($en $(, $arg)*),
        }
    };
}
pub(crate) use localize;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_round_trip_and_unknown_language_fallback() {
        for lang in [Language::English, Language::Spanish] {
            assert_eq!(Language::from_code(lang.code()), lang);
        }
        assert_eq!(Language::from_code("en\n"), Language::English);
        assert_eq!(Language::from_code("?"), Language::Spanish);
    }
}
