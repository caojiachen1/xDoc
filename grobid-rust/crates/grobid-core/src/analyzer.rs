//! Port of `org.grobid.core.analyzers.GrobidAnalyzer` / `GrobidDefaultAnalyzer`.
//!
//! The Java tokenizer is `java.util.StringTokenizer(text, delimiters, true)`:
//! every delimiter character becomes its own token, and every maximal run of
//! non-delimiter characters becomes one token. That is reproduced literally
//! below because the CRF feature vectors are built from these exact boundaries.

use crate::layout::LayoutToken;
use crate::unicode::normalise_text;

/// `TextUtilities.delimiters` = `"\n\r\t\f\u00A0\u200C" + fullPunctuations`
pub const DELIMITERS: &str = "\n\r\t\u{000C}\u{00A0}\u{200C}(（[ •*,:;?.!/)）-−–‐«»„\"“”‘’'`$#@]*\u{2666}\u{2665}\u{2663}\u{2660}\u{00A0}。、，・";

pub fn is_delimiter(c: char) -> bool {
    DELIMITERS.contains(c)
}

/// `GrobidDefaultAnalyzer.tokenize(String)`
pub fn tokenize(text: &str) -> Vec<String> {
    let normalised = normalise_text(text);
    tokenize_normalised(&normalised)
}

/// Tokenize an already `normaliseText`-ed string. The ALTO handler normalises
/// the token content before calling the analyzer, so the split has to be
/// available without normalising twice.
pub fn tokenize_normalised(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if is_delimiter(c) {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            out.push(c.to_string());
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// `GrobidDefaultAnalyzer.tokenizeWithLayoutToken` — offsets are cumulative
/// character counts, and a token is flagged when a newline follows it.
pub fn tokenize_with_layout_token(text: &str) -> Vec<LayoutToken> {
    let tokens = tokenize(text);
    let mut out = Vec::with_capacity(tokens.len());
    let mut pos = 0i32;
    for (i, tok) in tokens.iter().enumerate() {
        let mut layout_token = LayoutToken::new(tok.clone());
        layout_token.offset = pos;
        pos += tok.chars().count() as i32;
        if i + 1 < tokens.len() && tokens[i + 1] == "\n" {
            layout_token.new_line_after = true;
        }
        out.push(layout_token);
    }
    out
}

/// `GrobidDefaultAnalyzer.retokenizeSubdigits`: split letter/digit boundaries.
/// `1m74` -> `1`, `m`, `74`
pub fn retokenize_subdigits(chunks: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in chunks {
        for part in split_letters_digits(chunk) {
            out.push(part);
        }
    }
    out
}

/// `GrobidDefaultAnalyzer.retokenizeSubdigitsFromLayoutToken`.
pub fn retokenize_subdigits_from_layout_token(tokens: &[crate::layout::LayoutToken]) -> Vec<crate::layout::LayoutToken> {
    let mut result = Vec::new();
    for token in tokens {
        if token.text.trim().is_empty() {
            result.push(token.clone());
        } else {
            let mut offset = token.offset;
            for part in split_letters_digits(&token.text) {
                let mut subtoken = token.clone();
                subtoken.text = part.clone();
                subtoken.offset = offset;
                offset += part.chars().count() as i32;
                result.push(subtoken);
            }
        }
    }
    result
}

fn split_letters_digits(token: &str) -> Vec<String> {
    // Java: split on `(?<=[\p{L}])(?=\d)|(?<=\d)(?=\D)`
    let chars: Vec<char> = token.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut prev: Option<char> = None;
    for &c in &chars {
        if let Some(p) = prev {
            let boundary = (p.is_alphabetic() && c.is_ascii_digit())
                || (p.is_ascii_digit() && !c.is_ascii_digit());
            if boundary && !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
        }
        current.push(c);
        prev = Some(c);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiters_are_split_out() {
        let toks = tokenize("Hello, world!");
        assert_eq!(
            toks,
            vec!["Hello", ",", " ", "world", "!", ""]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn space_is_a_delimiter() {
        // every maximal run of non-delimiters is one token; the space between
        // words is itself a token
        assert_eq!(tokenize("a b"), vec!["a", " ", "b"]);
    }

    #[test]
    fn subdigit_split_matches_regex() {
        assert_eq!(split_letters_digits("1m74"), vec!["1", "m", "74"]);
        assert_eq!(split_letters_digits("abc"), vec!["abc"]);
    }

    #[test]
    fn offsets_are_cumulative() {
        let toks = tokenize_with_layout_token("ab cd");
        let offsets: Vec<i32> = toks.iter().map(|t| t.offset).collect();
        // Java advances by the previous token's length only, so the space token
        // starts at index 2 and "cd" at 3.
        assert_eq!(offsets, vec![0, 2, 3]);
    }
}
