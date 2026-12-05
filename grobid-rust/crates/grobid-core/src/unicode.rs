//! Port of `org.grobid.core.utilities.UnicodeUtil` and small pieces of
//! `org.grobid.core.utilities.TextUtilities`.

/// `UnicodeUtil.normaliseText`
///
/// Order matters in the Java implementation: horizontal spaces collapse to U+0020
/// first, then `\r\n` collapses to one `\n`, then every remaining vertical space
/// becomes `\n`, then dash/low-line/vertical-line/bullet/parenthesis folding.
pub fn normalise_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // 1. horizontal white space -> ' '
        if is_horizontal_whitespace(c) {
            out.push(' ');
        } else if c == '\r' && i + 1 < chars.len() && chars[i + 1] == '\n' {
            // 2. "\r\n" is one single newline
            out.push('\n');
            i += 1;
        } else if is_new_line_char(c) {
            // 3. every vertical white space -> '\n'
            out.push('\n');
        } else if is_dash(c) {
            out.push('-');
        } else if is_horizontal_low_line(c) {
            out.push('_');
        } else if is_vertical_line(c) {
            out.push('|');
        } else if is_bullet(c) {
            out.push('\u{2022}');
        } else if is_open_parenthesis(c) {
            out.push('(');
        } else if is_close_parenthesis(c) {
            out.push(')');
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// `StringUtils.normalizeSpace` — trim and collapse every whitespace run to one space.
pub fn normalize_space(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `UnicodeUtil.normaliseTextAndRemoveSpaces`
pub fn normalise_text_and_remove_spaces(text: &str) -> String {
    normalise_text(text)
        .chars()
        .filter(|c| *c != ' ' && *c != '\n')
        .collect()
}

fn is_horizontal_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{180E}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

fn is_new_line_char(c: char) -> bool {
    matches!(
        c,
        '\u{000C}' | '\u{000A}' | '\u{000D}' | '\u{000B}' | '\u{0085}' | '\u{2029}' | '\u{2028}'
    )
}

/// `\p{Pd}` plus U+2212 MINUS SIGN.
fn is_dash(c: char) -> bool {
    matches!(
        c,
        '\u{002D}'
            | '\u{058A}'
            | '\u{05BE}'
            | '\u{1400}'
            | '\u{1806}'
            | '\u{2010}'..='\u{2015}'
            | '\u{2E17}'
            | '\u{2E1A}'
            | '\u{2E3A}'
            | '\u{2E3B}'
            | '\u{2E40}'
            | '\u{301C}'
            | '\u{3030}'
            | '\u{30A0}'
            | '\u{FE31}'
            | '\u{FE32}'
            | '\u{FE58}'
            | '\u{FE63}'
            | '\u{FF0D}'
            | '\u{2212}'
    )
}

fn is_horizontal_low_line(c: char) -> bool {
    matches!(
        c,
        '\u{005F}'
            | '\u{203F}'
            | '\u{2040}'
            | '\u{2054}'
            | '\u{FE4D}'
            | '\u{FE4E}'
            | '\u{FE4F}'
            | '\u{FF3F}'
            | '\u{FE33}'
            | '\u{FE34}'
    )
}

fn is_vertical_line(c: char) -> bool {
    matches!(c, '\u{007C}' | '\u{01C0}' | '\u{05C0}' | '\u{2223}' | '\u{2758}')
}

fn is_bullet(c: char) -> bool {
    matches!(
        c,
        '\u{2022}'
            | '\u{2023}'
            | '\u{25E6}'
            | '\u{2043}'
            | '\u{204C}'
            | '\u{204D}'
            | '\u{2219}'
            | '\u{25D8}'
            | '\u{29BE}'
            | '\u{29BF}'
            | '\u{23FA}'
            | '\u{25CF}'
            | '\u{26AB}'
            | '\u{2B24}'
            | '\u{00B7}'
    )
}

fn is_open_parenthesis(c: char) -> bool {
    matches!(
        c,
        '\u{0028}' | '\u{FF08}' | '\u{27EE}' | '\u{2985}' | '\u{2768}' | '\u{276A}' | '\u{27EC}'
    )
}

fn is_close_parenthesis(c: char) -> bool {
    matches!(
        c,
        '\u{0029}' | '\u{FF09}' | '\u{27EF}' | '\u{2986}' | '\u{2769}' | '\u{276B}' | '\u{27ED}'
    )
}

/// `TextUtilities.clean`: PDF ligature folding, quote and bullet unification,
/// and the author-marker spacing hack.
pub fn clean(token: &str) -> String {
    let mut out = String::with_capacity(token.len() + 4);
    for c in token.chars() {
        match c {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB06}' => out.push_str("st"),
            '\u{FB05}' => out.push_str("ft"),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => out.push('"'),
            '\u{2019}' | '\u{2018}' => out.push('\''),
            '\u{2022}' | '\u{2023}' | '\u{2043}' | '\u{204C}' | '\u{204D}' | '\u{2219}'
            | '\u{25C9}' | '\u{25D8}' | '\u{25E6}' | '\u{2619}' | '\u{2765}' | '\u{2767}'
            | '\u{29BE}' | '\u{29BF}' => out.push('\u{2022}'),
            '\u{2217}' => out.push_str(" * "),
            '\u{2020}' | '\u{2021}' | '\u{00A7}' | '\u{00B6}' | '\u{204B}' | '\u{01C2}' => {
                out.push(' ');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// `TextUtilities.prefix`
pub fn prefix(s: &str, count: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < count {
        return s.to_string();
    }
    chars[..count].iter().collect()
}

/// `TextUtilities.suffix`
pub fn suffix(s: &str, count: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < count {
        return s.to_string();
    }
    chars[chars.len() - count..].iter().collect()
}

/// `TextUtilities.filterLine`
pub fn filter_line(line: &str) -> bool {
    line.is_empty() || line.contains("@IMAGE") || line.contains("@PAGE")
}

pub const FULL_PUNCTUATIONS: &str = "(（[ •*,:;?.!/)）-−–‐«»„\"“”‘’'`$#@]*\u{2666}\u{2665}\u{2663}\u{2660}\u{00A0}。、，・";

/// `TextUtilities.punctuationProfile`
pub fn punctuation_profile(line: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    let mut profile = String::new();
    for c in line.chars() {
        if c == ' ' {
            continue;
        }
        if FULL_PUNCTUATIONS.contains(c) {
            profile.push(c);
        }
    }
    profile
}

// ---------------------------------------------------------------------------
// Java `Character` predicates.
//
// Rust's `char::is_uppercase`/`is_lowercase` map to the same Unicode properties
// Java uses, but `char::is_numeric` also covers Nl/No while `Character.isDigit`
// is Nd only. The CRF feature "digit" is built from `isDigit`, so the table
// below is deliberately Nd-only.
// ---------------------------------------------------------------------------

pub fn is_upper(c: char) -> bool {
    c.is_uppercase()
}

pub fn is_lower(c: char) -> bool {
    c.is_lowercase()
}

pub fn is_digit(c: char) -> bool {
    if c.is_ascii_digit() {
        return true;
    }
    let u = c as u32;
    const ND: &[(u32, u32)] = &[
        (0x0660, 0x0669),
        (0x06F0, 0x06F9),
        (0x07C0, 0x07C9),
        (0x0966, 0x096F),
        (0x09E6, 0x09EF),
        (0x0A66, 0x0A6F),
        (0x0AE6, 0x0AEF),
        (0x0B66, 0x0B6F),
        (0x0BE6, 0x0BEF),
        (0x0C66, 0x0C6F),
        (0x0CE6, 0x0CEF),
        (0x0D66, 0x0D6F),
        (0x0DE6, 0x0DEF),
        (0x0E50, 0x0E59),
        (0x0ED0, 0x0ED9),
        (0x0F20, 0x0F29),
        (0x1040, 0x1049),
        (0x1090, 0x1099),
        (0x17E0, 0x17E9),
        (0x1810, 0x1819),
        (0x1946, 0x194F),
        (0x19D0, 0x19D9),
        (0x1A80, 0x1A89),
        (0x1A90, 0x1A99),
        (0x1B50, 0x1B59),
        (0x1BB0, 0x1BB9),
        (0x1C40, 0x1C49),
        (0x1C50, 0x1C59),
        (0xA620, 0xA629),
        (0xA8D0, 0xA8D9),
        (0xA900, 0xA909),
        (0xA9D0, 0xA9D9),
        (0xA9F0, 0xA9F9),
        (0xAA50, 0xAA59),
        (0xABF0, 0xABF9),
        (0xFF10, 0xFF19),
        (0x104A0, 0x104A9),
        (0x10D30, 0x10D39),
        (0x11066, 0x1106F),
        (0x110F0, 0x110F9),
        (0x11136, 0x1113F),
        (0x111D0, 0x111D9),
        (0x112F0, 0x112F9),
        (0x11450, 0x11459),
        (0x114D0, 0x114D9),
        (0x11650, 0x11659),
        (0x116C0, 0x116C9),
        (0x11730, 0x11739),
        (0x118E0, 0x118E9),
        (0x11950, 0x11959),
        (0x11C50, 0x11C59),
        (0x11D50, 0x11D59),
        (0x11DA0, 0x11DA9),
        (0x16A60, 0x16A69),
        (0x16AC0, 0x16AC9),
        (0x16B50, 0x16B59),
        (0x1D7CE, 0x1D7FF),
        (0x1E140, 0x1E149),
        (0x1E2F0, 0x1E2F9),
        (0x1E950, 0x1E959),
        (0x1FBF0, 0x1FBF9),
    ];
    ND.iter().any(|&(lo, hi)| u >= lo && u <= hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise_collapses_horizontal_space() {
        assert_eq!(normalise_text("a\u{00A0}b\u{2003}c"), "a b c");
    }

    #[test]
    fn normalise_crlf_is_one_newline() {
        assert_eq!(normalise_text("a\r\nb"), "a\nb");
        assert_eq!(normalise_text("a\rb"), "a\nb");
    }

    #[test]
    fn clean_folds_ligatures_and_quotes() {
        assert_eq!(clean("\u{FB01}nd \u{201C}x\u{201D}"), "find \"x\"");
        assert_eq!(clean("a\u{2020}"), "a \u{2020}");
    }

    #[test]
    fn prefix_suffix_match_java_short_string_behaviour() {
        assert_eq!(prefix("ab", 4), "ab");
        assert_eq!(suffix("ab", 4), "ab");
        assert_eq!(prefix("abcd", 2), "ab");
        assert_eq!(suffix("abcd", 2), "cd");
    }
}

// ---------------------------------------------------------------------------
// `TextUtilities` string helpers.
// ---------------------------------------------------------------------------

/// `Character.isLetter` — general categories L*, i.e. alphabetic but not the
/// numeric letter forms (`Nl`) that Rust folds into `is_alphabetic`.
pub fn is_letter(c: char) -> bool {
    c.is_alphabetic() && !c.is_numeric()
}

/// `TextUtilities.prefix` — Java `String.substring` counts UTF-16 units.
pub fn prefix_utf16(s: &str, count: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    if units.len() < count {
        return s.to_string();
    }
    String::from_utf16_lossy(&units[..count])
}

/// `TextUtilities.suffix`
pub fn suffix_utf16(s: &str, count: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    if units.len() < count {
        return s.to_string();
    }
    String::from_utf16_lossy(&units[units.len() - count..])
}

/// `TextUtilities.isAllUpperCase`
pub fn is_all_upper_case(text: &str) -> bool {
    text.chars().all(is_upper)
}

/// `TextUtilities.isAllLowerCase`
pub fn is_all_lower_case(text: &str) -> bool {
    text.chars().all(is_lower)
}

/// `TextUtilities.test_digit` — true when the token contains any digit.
pub fn test_digit(tok: &str) -> bool {
    tok.chars().any(is_digit)
}

/// `TextUtilities.isAllUpperCaseOrDigitOrDot`
pub fn is_all_upper_case_or_digit_or_dot(text: &str) -> bool {
    text.chars()
        .all(|c| is_upper(c) || is_digit(c) || c == '.')
}

/// `TextUtilities.getFirstToken`
pub fn get_first_token(section: &str) -> &str {
    match section.find(' ') {
        Some(0) => get_first_token(&section[1..]),
        Some(index) => &section[..index],
        None => section,
    }
}

/// `TextUtilities.getLastToken`
pub fn get_last_token(section: &str) -> &str {
    match section.rfind(' ') {
        Some(index) => &section[index + 1..],
        None => section,
    }
}

fn shape_of(word: &str) -> Vec<char> {
    word.chars()
        .map(|c| {
            if is_letter(c) {
                if is_upper(c) {
                    'X'
                } else {
                    'x'
                }
            } else if is_digit(c) {
                'd'
            } else {
                c
            }
        })
        .collect()
}

/// `TextUtilities.wordShape` — first character, collapsed middle, last two.
///
/// The Java loop reads `shape.charAt(i)` before checking the bound, so it never
/// compacts the final character; the port keeps that order on purpose.
pub fn word_shape(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let shape = shape_of(word);
    let mut out = String::new();
    out.push(shape[0]);

    let suffix: String = if shape.len() > 2 {
        shape[shape.len() - 2..].iter().collect()
    } else if shape.len() > 1 {
        shape[shape.len() - 1..].iter().collect()
    } else {
        String::new()
    };

    let mut middle = String::new();
    if shape.len() > 3 {
        let mut ch = shape[1];
        let mut i = 1usize;
        while i < shape.len() - 2 {
            middle.push(ch);
            while ch == shape[i] && i < shape.len() - 2 {
                i += 1;
            }
            ch = shape[i];
            i += 1;
        }
        if ch != middle.chars().last().unwrap() {
            middle.push(ch);
        }
    }

    out.push_str(&middle);
    out.push_str(&suffix);
    out
}

/// `TextUtilities.wordShapeTrimmed` — collapse every run of equal shape chars.
pub fn word_shape_trimmed(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let shape = shape_of(word);
    let mut middle = String::new();
    let mut ch = shape[0];
    let mut i = 0usize;
    while i < shape.len() {
        middle.push(ch);
        while ch == shape[i] && i < shape.len() - 1 {
            i += 1;
        }
        ch = shape[i];
        i += 1;
    }
    if ch != middle.chars().last().unwrap() {
        middle.push(ch);
    }
    middle
}

/// `TextUtilities.capitalizeFully` — upper-cases the first letter of every
/// delimiter-separated run, lower-cases the rest. Java works per `char`, so the
/// port takes the first char of a possible multi-char uppercase expansion.
pub fn capitalize_fully(input: &str, delimiters: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut to_upper = true;
    for ch in input.chars() {
        if delimiters.contains(ch) {
            to_upper = true;
            output.push(ch);
        } else if to_upper {
            output.extend(ch.to_uppercase().take(1));
            to_upper = false;
        } else {
            output.extend(ch.to_lowercase().take(1));
        }
    }
    output
}

/// `TextUtilities.cleanField` — trims leading/trailing field punctuation and,
/// optionally, trailing stopwords. Mirrors the Java char-index loop.
pub fn clean_field(input: &str, apply_stopwords_filter: bool) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let mut value = input.replace(",,", ",").replace(", ,", ",");
    let chars: Vec<char> = value.chars().collect();

    let mut end = chars.len();
    for i in (1..chars.len()).rev() {
        let c = chars[i];
        if matches!(c, ',' | ' ' | '.' | '-' | '_' | '/' | ':') {
            end = i;
        } else if c == ';' {
            let entity = (3..=6).any(|back| i >= back && chars[i - back] == '&');
            if entity {
                break;
            }
            end = i;
        } else {
            break;
        }
    }
    value = chars[..end].iter().collect();

    let chars: Vec<char> = value.chars().collect();
    let mut start = 0usize;
    for (i, c) in chars.iter().enumerate() {
        if matches!(c, ',' | ' ' | '.' | ';' | '-' | '_' | ':') {
            start = i + 1;
        } else {
            break;
        }
    }
    value = chars[start..].iter().collect::<String>().trim().to_string();

    if value.ends_with(')') && value.starts_with('(') {
        value = value[1..value.len() - 1].trim().to_string();
    }
    if value.len() > 12 && value.ends_with("&quot;") && value.starts_with("&quot;") {
        value = value[6..value.len() - 6].trim().to_string();
    }

    if apply_stopwords_filter {
        const STOPWORDS: [&str; 11] = [
            "the", "of", "and", "du", "de le", "de la", "des", "der", "an", "und", "for",
        ];
        loop {
            let mut stop = true;
            for word in STOPWORDS {
                let suffix = format!(" {word}");
                if value.ends_with(&suffix) {
                    value.truncate(value.len() - word.len());
                    value = value.trim().to_string();
                    stop = false;
                    break;
                }
            }
            if stop {
                break;
            }
        }
    }

    Some(value.trim().to_string())
}

/// `TextUtilities.HTMLEncode` with `fullHTML = false`: escapes the five XML
/// specials, leaves existing entities alone, and collapses consecutive spaces.
pub fn html_encode(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut last_blank = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            if last_blank {
                last_blank = false;
            } else {
                last_blank = true;
                out.push(' ');
            }
        } else {
            last_blank = false;
            match c {
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                '&' => {
                    let rest: String = chars[i..].iter().take(6).collect();
                    let skip = rest.starts_with("&amp;")
                        || rest.starts_with("&quot;")
                        || rest.starts_with("&lt;")
                        || rest.starts_with("&gt;");
                    if skip {
                        out.push('&');
                    } else {
                        out.push_str("&amp;");
                    }
                }
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
        }
        i += 1;
    }
    out
}

/// Escape text for an XML text node: only `&`, `<` and `>`.
pub fn xml_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}
