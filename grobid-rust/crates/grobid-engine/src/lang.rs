//! `org.grobid.core.lang` — the detector interface plus a deterministic
//! stop-word detector. The Java build uses Cybozu n-grams; the public behaviour
//! (ISO 639-1 code for the header language) is what the TEI writer needs.

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Language {
    English,
    French,
    German,
    Italian,
    Spanish,
    Portuguese,
    Dutch,
    Russian,
    Chinese,
    Japanese,
    Korean,
}

impl Language {
    pub fn iso639_1(&self) -> &'static str {
        match self {
            Self::English => "en",
            Self::French => "fr",
            Self::German => "de",
            Self::Italian => "it",
            Self::Spanish => "es",
            Self::Portuguese => "pt",
            Self::Dutch => "nl",
            Self::Russian => "ru",
            Self::Chinese => "zh",
            Self::Japanese => "ja",
            Self::Korean => "ko",
        }
    }

    pub fn from_iso639_1(code: &str) -> Option<Self> {
        Some(match code {
            "en" => Self::English,
            "fr" => Self::French,
            "de" => Self::German,
            "it" => Self::Italian,
            "es" => Self::Spanish,
            "pt" => Self::Portuguese,
            "nl" => Self::Dutch,
            "ru" => Self::Russian,
            "zh" => Self::Chinese,
            "ja" => Self::Japanese,
            "ko" => Self::Korean,
            _ => return None,
        })
    }
}

const STOPWORDS_EN: &[&str] = &[
    "the", "of", "and", "to", "in", "is", "that", "for", "with", "this", "are", "by", "from",
];
const STOPWORDS_FR: &[&str] = &["le", "la", "les", "des", "et", "est", "que", "pour", "dans", "une"];
const STOPWORDS_DE: &[&str] = &["der", "die", "das", "und", "ist", "von", "mit", "den", "ein", "zu"];
const STOPWORDS_IT: &[&str] = &["il", "lo", "la", "gli", "le", "di", "che", "per", "con", "una"];
const STOPWORDS_ES: &[&str] = &["el", "la", "los", "las", "de", "que", "por", "con", "una", "para"];
const STOPWORDS_PT: &[&str] = &["o", "a", "os", "as", "de", "que", "por", "com", "uma", "para"];
const STOPWORDS_NL: &[&str] = &["de", "het", "een", "van", "en", "dat", "voor", "met", "zijn"];

fn score(text: &str, stopwords: &[&str]) -> usize {
    let lowercase = text.to_lowercase();
    let words: Vec<&str> = lowercase
        .split(|ch: char| !ch.is_alphabetic())
        .filter(|word| !word.is_empty())
        .collect();
    words
        .iter()
        .filter(|word| stopwords.contains(word))
        .count()
}

/// `LanguageDetector.detectLanguage`: the best-scoring Latin-script language,
/// falling back to English.
pub fn detect(text: &str) -> Language {
    if text.chars().any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)) {
        return Language::Chinese;
    }
    if text.chars().any(|ch| ('\u{3040}'..='\u{30ff}').contains(&ch)) {
        return Language::Japanese;
    }
    if text.chars().any(|ch| ('\u{ac00}'..='\u{d7af}').contains(&ch)) {
        return Language::Korean;
    }
    if text.chars().any(|ch| ('\u{0400}'..='\u{04ff}').contains(&ch)) {
        return Language::Russian;
    }

    let candidates = [
        (Language::English, STOPWORDS_EN),
        (Language::French, STOPWORDS_FR),
        (Language::German, STOPWORDS_DE),
        (Language::Italian, STOPWORDS_IT),
        (Language::Spanish, STOPWORDS_ES),
        (Language::Portuguese, STOPWORDS_PT),
        (Language::Dutch, STOPWORDS_NL),
    ];
    let mut best = (Language::English, 0usize);
    for (language, words) in candidates {
        let score = score(text, words);
        if score > best.1 {
            best = (language, score);
        }
    }
    best.0
}

/// `LanguageDetector.detectLanguage(String)` returning the ISO code.
pub fn detect_iso(text: &str) -> &'static str {
    detect(text).iso639_1()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_english_and_french() {
        assert_eq!(
            detect("The analysis of the universe and the data is in this paper"),
            Language::English
        );
        assert_eq!(
            detect("Le modele de la structure et les donnees pour une analyse"),
            Language::French
        );
    }
}
