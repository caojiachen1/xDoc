//! Port of `org.grobid.core.features.FeatureFactory` and
//! `org.grobid.core.features.FeaturesVectorHeader`.
//!
//! `print_vector` must stay byte-identical to the Java string builder: the CRF
//! observation strings are built by concatenating these columns, so a single
//! extra or missing space changes every feature and silently degrades the model.

use grobid_core::lexicon::Lexicon;
use grobid_core::unicode::{is_digit, prefix, suffix};

pub struct FeatureFactory<'a> {
    pub lexicon: &'a Lexicon,
}

impl<'a> FeatureFactory<'a> {
    pub fn new(lexicon: &'a Lexicon) -> Self {
        Self { lexicon }
    }

    /// `test_all_capital`: true when the token contains no lowercase character
    /// (digits and punctuation are ignored).
    pub fn test_all_capital(&self, tok: &str) -> bool {
        if tok.is_empty() {
            return false;
        }
        !tok.chars().any(|c| c.is_lowercase())
    }

    /// `test_first_capital`.
    pub fn test_first_capital(&self, tok: &str) -> bool {
        tok.chars().next().map(char::is_uppercase).unwrap_or(false)
    }

    /// `test_number`.
    pub fn test_number(&self, tok: &str) -> bool {
        !tok.is_empty() && tok.chars().all(is_digit)
    }

    /// `test_digit`: at least one digit.
    pub fn test_digit(&self, tok: &str) -> bool {
        tok.chars().any(is_digit)
    }

    /// `test_common`: gazetteer word lookup on the trimmed lowercase token.
    pub fn test_common(&self, tok: &str) -> bool {
        if tok.is_empty() {
            return false;
        }
        self.lexicon.in_dictionary(tok.trim().to_lowercase().as_str())
    }

    /// `test_names`: first name or family name.
    pub fn test_names(&self, tok: &str) -> bool {
        let lower = tok.to_lowercase();
        self.lexicon.in_first_names(&lower) || self.lexicon.in_last_names(&lower)
    }

    pub fn test_first_names(&self, tok: &str) -> bool {
        self.lexicon.in_first_names(&tok.to_lowercase())
    }

    pub fn test_last_names(&self, tok: &str) -> bool {
        self.lexicon.in_last_names(&tok.to_lowercase())
    }

    pub fn test_month(&self, tok: &str) -> bool {
        const MONTHS: [&str; 24] = [
            "january", "february", "march", "april", "may", "june", "july", "august", "september",
            "october", "november", "december", "jan", "feb", "mar", "apr", "may", "jun", "jul",
            "aug", "sep", "oct", "nov", "dec",
        ];
        let lower = tok.to_lowercase();
        MONTHS.contains(&lower.as_str())
    }

    /// `isPunct = Pattern.compile("^[\\,\\:;\\?\\.]+$")`
    pub fn is_punct(&self, tok: &str) -> bool {
        !tok.is_empty() && tok.chars().all(|c| matches!(c, ',' | ':' | ';' | '?' | '.'))
    }

    /// `year = Pattern.compile("[1,2][0-9][0-9][0-9]")` used through `find()`.
    pub fn is_year(&self, tok: &str) -> bool {
        let chars: Vec<char> = tok.chars().collect();
        if chars.len() < 4 {
            return false;
        }
        chars.windows(4).any(|w| {
            matches!(w[0], '1' | '2' | ',' | ']' | '[')
                && w[1].is_ascii_digit()
                && w[2].is_ascii_digit()
                && w[3].is_ascii_digit()
        })
    }

    /// `isDigit = Pattern.compile("^\\d+$")` used through `find()`.
    pub fn is_all_digits(&self, tok: &str) -> bool {
        !tok.is_empty() && tok.chars().all(is_digit)
    }

    /// `http = Pattern.compile("http(s)?")` used through `find()`.
    pub fn is_http(&self, tok: &str) -> bool {
        tok.contains("http")
    }

    /// `email` — the Java pattern is an anchored RFC-ish expression; this is the
    /// same accept/reject decision for the shapes that occur in PDFs.
    pub fn is_email(&self, tok: &str) -> bool {
        let Some((local, domain)) = tok.split_once('@') else {
            return false;
        };
        if local.is_empty() || domain.is_empty() || local.contains('@') {
            return false;
        }
        let local_ok = local.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '\'' | '^' | '&' | '/' | '+' | '-' | '.')
        }) && !local.starts_with('.')
            && !local.ends_with('.')
            && !local.contains("..");
        if !local_ok {
            return false;
        }
        let domain = domain.strip_suffix('.').unwrap_or(domain);
        if domain.is_empty() {
            return false;
        }
        // IPv4 literal, optionally bracketed
        let bare = domain
            .strip_prefix('[')
            .and_then(|d| d.strip_suffix(']'))
            .unwrap_or(domain);
        if bare.split('.').count() == 4
            && bare
                .split('.')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()) && part.len() <= 3)
        {
            return true;
        }
        let labels: Vec<&str> = domain.split('.').collect();
        if labels.len() < 2 {
            return false;
        }
        let last = labels[labels.len() - 1];
        last.len() >= 2
            && last.chars().all(|c| c.is_ascii_alphabetic())
            && labels[..labels.len() - 1].iter().all(|label| {
                !label.is_empty()
                    && label
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
    }

    /// `FeatureFactory.getPattern` — letters only, lowercased.
    pub fn get_pattern(&self, text: &str) -> String {
        text.chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    }

    /// `linearScaling(int pos, int total, int nbBins)`
    pub fn linear_scaling(&self, pos: f64, total: f64, nb_bins: i32) -> i32 {
        if pos >= total {
            return nb_bins;
        }
        if pos <= 0.0 {
            return 0;
        }
        let rel = pos / total;
        (rel * nb_bins as f64) as i32
    }
}

/// `FeaturesVectorHeader`
#[derive(Default, Clone)]
pub struct FeaturesVectorHeader {
    pub string: Option<String>,
    pub label: Option<String>,
    pub block_status: Option<&'static str>,
    pub line_status: Option<&'static str>,
    pub alignment_status: Option<&'static str>,
    pub font_status: Option<&'static str>,
    pub bold: bool,
    pub italic: bool,
    pub capitalisation: Option<&'static str>,
    pub digit: Option<&'static str>,
    pub single_char: bool,
    pub proper_name: bool,
    pub common_name: bool,
    pub location_name: bool,
    pub year: bool,
    pub month: bool,
    pub email: bool,
    pub http: bool,
    pub punct_type: Option<&'static str>,
    pub font_size: Option<&'static str>,
    pub largest_font: bool,
    pub smallest_font: bool,
    pub larger_than_average_font: bool,
}

impl FeaturesVectorHeader {
    pub fn print_vector(&self) -> Option<String> {
        let string = self.string.as_ref()?;
        if string.is_empty() {
            return None;
        }
        let mut res = String::with_capacity(160);
        res.push_str(string);

        // lowercase string
        res.push(' ');
        res.push_str(&string.to_lowercase());

        // prefix (4)
        for n in 1..=4 {
            res.push(' ');
            res.push_str(&prefix(string, n));
        }
        // suffix (4)
        for n in 1..=4 {
            res.push(' ');
            res.push_str(&suffix(string, n));
        }

        res.push(' ');
        res.push_str(self.block_status.unwrap_or(""));
        res.push(' ');
        res.push_str(self.line_status.unwrap_or(""));
        res.push(' ');
        res.push_str(self.alignment_status.unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_status.unwrap_or(""));
        res.push(' ');
        res.push_str(self.font_size.unwrap_or(""));

        res.push_str(if self.bold { " 1" } else { " 0" });
        res.push_str(if self.italic { " 1" } else { " 0" });

        if self.digit == Some("ALLDIGIT") {
            res.push_str(" NOCAPS");
        } else {
            res.push(' ');
            res.push_str(self.capitalisation.unwrap_or(""));
        }

        res.push(' ');
        res.push_str(self.digit.unwrap_or(""));

        res.push_str(if self.single_char { " 1" } else { " 0" });
        res.push_str(if self.proper_name { " 1" } else { " 0" });
        res.push_str(if self.common_name { " 1" } else { " 0" });
        res.push_str(if self.year { " 1" } else { " 0" });
        res.push_str(if self.month { " 1" } else { " 0" });
        res.push_str(if self.location_name { " 1" } else { " 0" });
        res.push_str(if self.email { " 1" } else { " 0" });
        res.push_str(if self.http { " 1" } else { " 0" });

        res.push(' ');
        res.push_str(self.punct_type.unwrap_or(""));

        res.push_str(if self.largest_font { " 1" } else { " 0" });
        res.push_str(if self.smallest_font { " 1" } else { " 0" });
        res.push_str(if self.larger_than_average_font { " 1" } else { " 0" });

        res.push(' ');
        res.push_str(self.label.as_deref().unwrap_or("0"));
        res.push('\n');
        Some(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_vector_shape() {
        let vector = FeaturesVectorHeader {
            string: Some("Title".into()),
            block_status: Some("BLOCKSTART"),
            line_status: Some("LINESTART"),
            alignment_status: Some("ALIGNEDLEFT"),
            font_status: Some("NEWFONT"),
            font_size: Some("HIGHERFONT"),
            capitalisation: Some("INITCAP"),
            digit: Some("NODIGIT"),
            punct_type: Some("NOPUNCT"),
            ..Default::default()
        };
        let out = vector.print_vector().unwrap();
        let fields: Vec<&str> = out.trim_end().split(' ').collect();
        // 1 + 1 + 4 + 4 + 5 + 2 + 1 + 1 + 1 + 7 + 1 + 3 + 1 = 32
        assert_eq!(fields.len(), 32);
        assert_eq!(fields[0], "Title");
        assert_eq!(fields[10], "BLOCKSTART");
        assert_eq!(fields.last().copied(), Some("0"));
    }
}
