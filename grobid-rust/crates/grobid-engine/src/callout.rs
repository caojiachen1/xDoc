//! `org.grobid.core.engines.citations.CalloutAnalyzer`.

use grobid_core::layout::LayoutToken;
use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub enum MarkerType {
    Unknown,
    BracketText,
    BracketNumber,
    ParenthesisText,
    ParenthesisNumber,
    SuperscriptNumber,
    Number,
    Roman,
}

impl MarkerType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown => "UNKNOWN",
            Self::BracketText => "BRACKET_TEXT",
            Self::BracketNumber => "BRACKET_NUMBER",
            Self::ParenthesisText => "PARENTHESIS_TEXT",
            Self::ParenthesisNumber => "PARENTHESIS_NUMBER",
            Self::SuperscriptNumber => "SUPERSCRIPT_NUMBER",
            Self::Number => "NUMBER",
            Self::Roman => "ROMAN",
        }
    }
}

fn bracket_text() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\[(.+)\]$").unwrap())
}

fn bracket_number() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\[(?:[0-9]{1,4}[a-f]?[-;•,]?(?:(?:and)|&|(?:et))?)+\]$").unwrap()
    })
}

fn parenthesis_text() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\((.+)\)$").unwrap())
}

fn parenthesis_number() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\((?:[0-9]{1,4}[a-f]?[-;•,]?(?:(?:and)|&|(?:et))?)+\)$").unwrap()
    })
}

fn number() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d+[a-f]?$").unwrap())
}

fn roman() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(IX|IV|V?I{0,3})$").unwrap())
}

/// `CalloutAnalyzer.getCalloutType`
pub fn get_callout_type(callout: &[LayoutToken]) -> MarkerType {
    let callout_string: String = callout.iter().map(|token| token.text.as_str()).collect();
    if callout_string.trim().is_empty() {
        return MarkerType::Unknown;
    }
    let callout_string = callout_string.replace(' ', "");

    let mut is_superscript = true;
    for token in callout {
        if token.text.trim().is_empty() {
            continue;
        }
        if !token.is_superscript() {
            is_superscript = false;
            break;
        }
    }

    if number().is_match(&callout_string) && is_superscript {
        return MarkerType::SuperscriptNumber;
    }
    if bracket_number().is_match(&callout_string) {
        return MarkerType::BracketNumber;
    }
    if parenthesis_number().is_match(&callout_string) {
        return MarkerType::ParenthesisNumber;
    }
    if bracket_text().is_match(&callout_string) {
        return MarkerType::BracketText;
    }
    if parenthesis_text().is_match(&callout_string) {
        return MarkerType::ParenthesisText;
    }
    if number().is_match(&callout_string) {
        return MarkerType::Number;
    }
    if roman().is_match(&callout_string) {
        return MarkerType::Roman;
    }
    MarkerType::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str) -> LayoutToken {
        LayoutToken::new(text)
    }

    #[test]
    fn detects_brackets_and_numbers() {
        assert_eq!(get_callout_type(&[token("[12]")]), MarkerType::BracketNumber);
        assert_eq!(get_callout_type(&[token("[abc]")]), MarkerType::BracketText);
        assert_eq!(get_callout_type(&[token("(3)")]), MarkerType::ParenthesisNumber);
        assert_eq!(get_callout_type(&[token("(see)")]), MarkerType::ParenthesisText);
        assert_eq!(get_callout_type(&[token("12")]), MarkerType::Number);
        assert_eq!(get_callout_type(&[token("IV")]), MarkerType::Roman);
        assert_eq!(get_callout_type(&[token("abc")]), MarkerType::Unknown);
    }
}
