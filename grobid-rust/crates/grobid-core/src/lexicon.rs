//! Port of `org.grobid.core.lexicon.Lexicon` (the lookups the header cascade
//! actually touches) plus a `FastMatcher` equivalent for gazetteer matching.
//!
//! The gazetteer files live in `grobid-home/lexicon` and are the same files the
//! Java side loads, so both implementations see identical data.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::analyzer;

static COUNTRY_CODES: OnceLock<HashMap<String, String>> = OnceLock::new();

/// `org.grobid.core.utilities.OffsetPosition` — inclusive token index range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffsetPosition {
    pub start: usize,
    pub end: usize,
}

impl OffsetPosition {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

/// `org.grobid.core.lexicon.Lexicon`
pub struct Lexicon {
    pub home: PathBuf,
    dictionary_en: HashSet<String>,
    first_names: HashSet<String>,
    last_names: HashSet<String>,
    countries: HashSet<String>,
    location_matcher: Option<FastMatcher>,
    city_matcher: Option<FastMatcher>,
    country_matcher: Option<FastMatcher>,
    journal_matcher: Option<FastMatcher>,
    abbrev_journal_matcher: Option<FastMatcher>,
    conference_matcher: Option<FastMatcher>,
    publisher_matcher: Option<FastMatcher>,
    collaboration_matcher: Option<FastMatcher>,
    funder_matcher: Option<FastMatcher>,
    research_infrastructure_matcher: Option<FastMatcher>,
    doi_matcher: Option<RegexLite>,
    arxiv_matcher: Option<RegexLite>,
    email_matcher: Option<RegexLite>,
    url_matcher: Option<RegexLite>,
    person_title_matcher: Option<FastMatcher>,
    person_suffix_matcher: Option<FastMatcher>,
}

impl Lexicon {
    /// An empty lexicon: every gazetteer lookup answers `false`. Used by unit
    /// tests that exercise control flow rather than lexical features.
    pub fn empty() -> Self {
        Self {
            home: PathBuf::new(),
            dictionary_en: HashSet::new(),
            first_names: HashSet::new(),
            last_names: HashSet::new(),
            countries: HashSet::new(),
            location_matcher: None,
            city_matcher: None,
            country_matcher: None,
            journal_matcher: None,
            abbrev_journal_matcher: None,
            conference_matcher: None,
            publisher_matcher: None,
            collaboration_matcher: None,
            funder_matcher: None,
            research_infrastructure_matcher: None,
            doi_matcher: None,
            arxiv_matcher: None,
            email_matcher: Some(RegexLite::email()),
            url_matcher: Some(RegexLite::url()),
            person_title_matcher: None,
            person_suffix_matcher: None,
        }
    }

    pub fn load(home: impl Into<PathBuf>) -> Result<Self, String> {
        let home = home.into();
        let lexicon_dir = home.join("lexicon");

        let mut dictionary_en = HashSet::new();
        load_lines(&lexicon_dir.join("wordforms/english.wf"), |line| {
            if line.trim().is_empty() {
                return true;
            }
            // `Lexicon.addDictionary`: multext rows, first tab-separated field is
            // the word form, stored verbatim (no lowercasing, no retokenisation).
            if let Some(word) = first_field(line, &['\t']) {
                dictionary_en.insert(word.to_string());
            }
            true
        })?;

        let mut first_names = HashSet::new();
        for file in ["names/names.female", "names/names.male", "names/firstname.5k"] {
            load_lines(&lexicon_dir.join(file), |line| {
                if let Some(word) = first_field(line, &['\t', '\n', '-']) {
                    let value = word.to_lowercase().trim().to_string();
                    if !value.is_empty() {
                        first_names.insert(value);
                    }
                }
                true
            })?;
        }

        let mut last_names = HashSet::new();
        for file in ["names/names.family", "names/lastname.5k"] {
            load_lines(&lexicon_dir.join(file), |line| {
                if let Some(word) = first_field(line, &['\t', '\n', '-']) {
                    let value = word.to_lowercase().trim().to_string();
                    if !value.is_empty() {
                        last_names.insert(value);
                    }
                }
                true
            })?;
        }

        let mut countries = HashSet::new();
        load_lines(&lexicon_dir.join("countries/location.country"), |line| {
            let value = line.trim().to_lowercase();
            if !value.is_empty() {
                countries.insert(value);
            }
            true
        })?;

        let location_matcher = FastMatcher::from_file(&lexicon_dir.join("places/location.txt"), false).ok();
        let city_matcher = FastMatcher::from_file(&lexicon_dir.join("places/cities15000.txt"), false).ok();
        let country_matcher = load_country_matcher(&lexicon_dir.join("countries/CountryCodes.xml"));
        let _ = COUNTRY_CODES.set(load_country_codes(
            &lexicon_dir.join("countries/CountryCodes.xml"),
        ));
        let journal_matcher = FastMatcher::from_file(&lexicon_dir.join("journals/journals.txt"), false).ok();
        let abbrev_journal_matcher =
            FastMatcher::from_file(&lexicon_dir.join("journals/abbrev_journals.txt"), false).ok();
        let conference_matcher =
            FastMatcher::from_file(&lexicon_dir.join("journals/proceedings.txt"), false).ok();
        let publisher_matcher =
            FastMatcher::from_file(&lexicon_dir.join("publishers/publishers.txt"), false).ok();
        let collaboration_matcher =
            FastMatcher::from_file(&lexicon_dir.join("organisations/inspire_collaborations.txt"), false)
                .ok();
        let funder_matcher =
            FastMatcher::from_file(&lexicon_dir.join("organisations/funders.txt"), true).ok();
        let research_infrastructure_matcher =
            FastMatcher::from_file(&lexicon_dir.join("organisations/research_infrastructures.txt"), true)
                .ok();
        let person_title_matcher =
            FastMatcher::from_file(&lexicon_dir.join("names/VincentNgPeopleTitles.txt"), false).ok();
        let person_suffix_matcher =
            FastMatcher::from_file(&lexicon_dir.join("names/suffix.txt"), false).ok();

        Ok(Self {
            home,
            dictionary_en,
            first_names,
            last_names,
            countries,
            location_matcher,
            city_matcher,
            country_matcher,
            journal_matcher,
            abbrev_journal_matcher,
            conference_matcher,
            publisher_matcher,
            collaboration_matcher,
            funder_matcher,
            research_infrastructure_matcher,
            doi_matcher: None,
            arxiv_matcher: None,
            email_matcher: Some(RegexLite::email()),
            url_matcher: Some(RegexLite::url()),
            person_title_matcher,
            person_suffix_matcher,
        })
    }

    pub fn in_dictionary(&self, s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        let mut value = s;
        if value.ends_with('.') || value.ends_with(',') || value.ends_with(':') || value.ends_with(';') {
            value = &value[..value.len() - 1];
        }
        if let Some(idx) = value.find('-') {
            let (left, right) = (&value[..idx], &value[idx + 1..]);
            return self.dictionary_en.contains(left) && self.dictionary_en.contains(right);
        }
        // `Lexicon.inDictionary` also splits a single space into two lookups.
        match value.find(' ') {
            Some(idx) => {
                let (left, right) = (&value[..idx], &value[idx + 1..]);
                self.dictionary_en.contains(left) && self.dictionary_en.contains(right)
            }
            None => self.dictionary_en.contains(value),
        }
    }

    pub fn in_first_names(&self, s: &str) -> bool {
        self.first_names.contains(s)
    }

    pub fn in_last_names(&self, s: &str) -> bool {
        self.last_names.contains(s)
    }

    pub fn is_country(&self, s: &str) -> bool {
        self.countries.contains(&s.to_lowercase())
    }

    pub fn token_positions_location_names(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        match &self.location_matcher {
            Some(matcher) => matcher.match_layout_tokens(tokens),
            None => Vec::new(),
        }
    }

    pub fn token_positions_city_names(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        match &self.city_matcher {
            Some(matcher) => matcher.match_layout_tokens(tokens),
            None => Vec::new(),
        }
    }

    /// `Lexicon.tokenPositionsCountryNames`.
    pub fn token_positions_country_names(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        match &self.country_matcher {
            Some(matcher) => matcher.match_layout_tokens(tokens),
            None => Vec::new(),
        }
    }

    pub fn token_positions_journal_names(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        self.journal_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    pub fn token_positions_abbrev_journal_names(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.abbrev_journal_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    pub fn token_positions_conference_names(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.conference_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    pub fn token_positions_publisher_names(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.publisher_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    pub fn token_positions_collaboration_names(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.collaboration_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    pub fn token_positions_funder_names(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.funder_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    pub fn token_positions_research_infrastructure_names(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.research_infrastructure_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    /// `Lexicon.tokenPositionsIdentifierPattern`: DOI matches merged with arXiv.
    pub fn token_positions_identifier_pattern(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        static DOI: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        static ARXIV: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let doi = DOI.get_or_init(|| regex::Regex::new(r"(10\.\d{4,5}/[\S]+[^;,.\s])").unwrap());
        let arxiv = ARXIV.get_or_init(|| {
            regex::Regex::new(
                r"(arXiv\s?(\.org)?\s?\:\s?\d{4}\s?\.\s?\d{4,5}(v\d+)?)|(arXiv\s?(\.org)?\s?\:\s?[ a-zA-Z\-\.]*\s?/\s?\d{7}(v\d+)?)",
            )
            .unwrap()
        });
        let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
        let mut positions = Vec::new();
        for m in doi.find_iter(&text) {
            positions.push((
                text[..m.start()].chars().count(),
                text[..m.end()].chars().count(),
            ));
        }
        for m in arxiv.find_iter(&text) {
            positions.push((
                text[..m.start()].chars().count(),
                text[..m.end()].chars().count(),
            ));
        }
        convert_string_offset_to_token_offset(&merge_positions(positions), tokens)
    }

    pub fn token_positions_email_pattern(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
        if !text.contains('@') {
            return Vec::new();
        }
        let Some(matcher) = &self.email_matcher else {
            return Vec::new();
        };
        convert_string_offset_to_token_offset(&matcher.find_all(&text), tokens)
    }

    pub fn token_positions_url_pattern(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        let Some(matcher) = &self.url_matcher else {
            return Vec::new();
        };
        let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
        convert_string_offset_to_token_offset(&matcher.find_all(&text), tokens)
    }
}

/// `java.util.StringTokenizer` semantics: split on any of `delims`, drop empty
/// runs, keep the first surviving field.
fn first_field<'a>(line: &'a str, delims: &[char]) -> Option<&'a str> {
    line.split(|c| delims.contains(&c)).find(|s| !s.is_empty())
}

/// Builds `Lexicon.countryPattern` from `lexicon/countries/CountryCodes.xml`.
/// `CountryCodeSaxParser` registers every `role="name"` / `role="nameAlt"` cell
/// (all languages) with the matcher; the values are lowercased there.
fn load_country_matcher(path: &Path) -> Option<FastMatcher> {
    let content = read_gazetteer(path).ok()?;
    let mut matcher = FastMatcher::new(false);
    let mut rest = content.as_str();
    while let Some(cell) = rest.find("<cell") {
        rest = &rest[cell..];
        let Some(tag_end) = rest.find('>') else { break };
        let attrs = &rest[..tag_end];
        rest = &rest[tag_end + 1..];
        let Some(value_end) = rest.find("</cell>") else { break };
        let value = &rest[..value_end];
        rest = &rest[value_end + 7..];
        if attrs.contains("role=\"name\"") || attrs.contains("role=\"nameAlt\"") {
            let name = value.trim().to_lowercase();
            if !name.is_empty() {
                matcher.add_term(&name);
            }
        }
    }
    if matcher.nodes.len() > 1 {
        Some(matcher)
    } else {
        None
    }
}

/// ISO alpha-2 lookup built from `CountryCodes.xml`, mirroring
/// `Lexicon.getCountryCode(String)`.
pub fn lookup_country_code(country: &str) -> Option<&'static str> {
    let codes = COUNTRY_CODES.get()?;
    codes.get(&country.trim().to_lowercase()).map(String::as_str)
}

fn load_country_codes(path: &Path) -> HashMap<String, String> {
    let Ok(content) = read_gazetteer(path) else {
        return HashMap::new();
    };
    let Ok(document) = roxmltree::Document::parse(&content) else {
        return HashMap::new();
    };
    let mut codes = HashMap::new();
    for row in document
        .descendants()
        .filter(|node| node.tag_name().name() == "row")
    {
        let Some(code) = row
            .children()
            .find(|node| node.attribute("role") == Some("a2code"))
            .and_then(|node| node.text())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        for cell in row.children().filter(|node| {
            matches!(node.attribute("role"), Some("name") | Some("nameAlt"))
        }) {
            if let Some(name) = cell.text().map(str::trim).filter(|value| !value.is_empty()) {
                codes.insert(name.to_lowercase(), code.to_string());
            }
        }
    }
    codes
}

/// Java opens these gazetteers with `InputStreamReader(..., UTF_8)`, whose
/// decoder substitutes U+FFFD for malformed bytes instead of failing. A few of
/// the shipped files are Latin-1 (`english.wf` has `Bogotá`, `Québec`), so the
/// lossy decode is required for byte-for-byte parity with the Java output.
fn read_gazetteer(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn load_lines<F: FnMut(&str) -> bool>(path: &Path, mut f: F) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let content = read_gazetteer(path)?;
    for line in content.lines() {
        f(line);
    }
    Ok(())
}

/// `Utilities.mergePositions` — sorts and merges overlapping character ranges.
fn merge_positions(mut positions: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    positions.sort_by_key(|&(start, end)| (start, end));
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in positions {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

/// `Lexicon.convertStringOffsetToTokenOffset`: translate character offsets into
/// inclusive token index ranges.
fn convert_string_offset_to_token_offset(
    positions: &[(usize, usize)],
    tokens: &[crate::layout::LayoutToken],
) -> Vec<OffsetPosition> {
    let mut result = Vec::new();
    for &(start, end) in positions {
        let mut cumul = 0usize;
        let mut found_start = None;
        let mut found_end = None;
        for (idx, token) in tokens.iter().enumerate() {
            let next = cumul + token.text.chars().count();
            if found_start.is_none() && start >= cumul && start < next {
                found_start = Some(idx);
            }
            if end > cumul && end <= next {
                found_end = Some(idx);
                break;
            }
            cumul = next;
        }
        if let (Some(s), Some(e)) = (found_start, found_end) {
            result.push(OffsetPosition::new(s, e));
        }
    }
    result
}

/// `org.grobid.core.lexicon.FastMatcher` — gazetteer matching over token streams.
///
/// Java builds a `Map<token, List<Term>>` trie and walks it forward, keeping the
/// longest match at each position. The structure below is the same idea with a
/// prefix-keyed map: `tokens[0] -> [term_tokens...]`, longest-first.
pub struct FastMatcher {
    nodes: Vec<FastMatcherNode>,
    case_sensitive: bool,
}

#[derive(Default)]
struct FastMatcherNode {
    children: HashMap<String, usize>,
    terminal: bool,
}

impl FastMatcher {
    pub fn new(case_sensitive: bool) -> Self {
        Self {
            nodes: vec![FastMatcherNode::default()],
            case_sensitive,
        }
    }

    pub fn from_file(path: &Path, case_sensitive: bool) -> Result<Self, String> {
        if !path.exists() {
            return Err(format!("missing gazetteer: {}", path.display()));
        }
        let content = read_gazetteer(path)?;
        let mut matcher = Self::new(case_sensitive);
        for line in content.lines() {
            if line.is_empty() {
                continue;
            }
            // `FastMatcher.loadTerms`: normalise, collapse whitespace, lowercase.
            let line = crate::unicode::normalise_text(line);
            let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            matcher.add_term(&line);
        }
        Ok(matcher)
    }

    pub fn add_term(&mut self, term: &str) {
        // `loadTerms` calls `loadTerm(..., ignoreDelimiters = true)`, so terms are
        // built from content tokens only; the matcher skips delimiters on the
        // document side too, which is how a term matches across punctuation.
        let mut node = 0usize;
        let mut advanced = false;
        for token in analyzer::tokenize(term) {
            if token.is_empty() || token == " " || token == "\n" {
                continue;
            }
            let mut chars = token.chars();
            if let (Some(only), None) = (chars.next(), chars.next()) {
                if analyzer::is_delimiter(only) {
                    continue;
                }
            }
            let key = if self.case_sensitive {
                token
            } else {
                token.to_lowercase()
            };
            node = match self.nodes[node].children.get(&key) {
                Some(&next) => next,
                None => {
                    self.nodes.push(FastMatcherNode::default());
                    let next = self.nodes.len() - 1;
                    self.nodes[node].children.insert(key, next);
                    next
                }
            };
            advanced = true;
        }
        if advanced {
            self.nodes[node].terminal = true;
        }
    }


    pub fn match_tokens(&self, tokens: &[String]) -> Vec<OffsetPosition> {
        self.match_texts(tokens.iter().map(|s| s.as_str()))
    }

    pub fn match_layout_tokens(&self, tokens: &[crate::layout::LayoutToken]) -> Vec<OffsetPosition> {
        self.match_texts(tokens.iter().map(|t| t.text.as_str()))
    }

    /// `FastMatcher.matchLayoutToken(tokens, ignoreDelimiters = true, caseSensitive = false)`.
    ///
    /// Every open match stays alive in parallel, so overlapping and nested terms
    /// both get reported — the header feature only needs the union, but the Java
    /// behaviour is reproduced as-is.
    fn match_texts<'a, I: Iterator<Item = &'a str>>(&self, texts: I) -> Vec<OffsetPosition> {
        let mut results = Vec::new();
        // (start position, last non-separator position, trie node)
        let mut open: Vec<(usize, usize, usize)> = Vec::new();

        for (position, text) in texts.enumerate() {
            if text == " " || text == "\n" {
                continue;
            }
            let mut chars = text.chars();
            let single = match (chars.next(), chars.next()) {
                (Some(only), None) => Some(only),
                _ => None,
            };
            if single.map(analyzer::is_delimiter).unwrap_or(false) {
                continue;
            }
            let key = if self.case_sensitive {
                text.to_string()
            } else {
                crate::unicode::normalise_text(text).to_lowercase()
            };

            let mut next_open = Vec::new();
            for &(start, last, node) in &open {
                if let Some(&child) = self.nodes[node].children.get(&key) {
                    next_open.push((start, position, child));
                }
                if self.nodes[node].terminal {
                    results.push(OffsetPosition::new(start, last));
                }
            }
            if let Some(&child) = self.nodes[0].children.get(&key) {
                next_open.push((position, position, child));
            }
            open = next_open;
        }

        for &(start, last, node) in &open {
            if self.nodes[node].terminal {
                results.push(OffsetPosition::new(start, last));
            }
        }
        results
    }
}

/// Minimal matcher for the two patterns the header cascade needs. Written by
/// hand instead of pulling a regex engine in: the shapes are fixed and simple.
pub struct RegexLite {
    kind: Kind,
}

enum Kind {
    Email,
    Url(regex::Regex),
}

impl RegexLite {
    pub fn email() -> Self {
        Self { kind: Kind::Email }
    }

    pub fn url() -> Self {
        Self {
            kind: Kind::Url(
                regex::Regex::new(
                    r"(?i)(https?|ftp)\s{0,2}:\s{0,2}//\s{0,2}[-A-Z0-9+&@#/%?=~_()|!:.;]*[-A-Z0-9+&@#/%=~_()]|www\s{0,2}\.\s{0,2}[-A-Z0-9+&@#/%?=~_()|!:.;]*[-A-Z0-9+&@#/%=~_()]",
                )
                .expect("url pattern"),
            ),
        }
    }

    pub fn find_all(&self, text: &str) -> Vec<(usize, usize)> {
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            match &self.kind {
                Kind::Url(pattern) => {
                    for found in pattern.find_iter(text) {
                        let start = text[..found.start()].chars().count();
                        let end = text[..found.end()].chars().count();
                        out.push((start, end));
                    }
                    return out;
                }
                Kind::Email => {
                    if chars[i] == '@' {
                        let start = i.saturating_sub(scan_local_part(&chars, i));
                        let end = i + 1 + scan_domain(&chars, i + 1);
                        if start < i && end > i + 1 {
                            out.push((start, end));
                            i = end;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
        out
    }
}

fn starts_with(chars: &[char], at: usize, needle: &str) -> bool {
    let n: Vec<char> = needle.chars().collect();
    if at + n.len() > chars.len() {
        return false;
    }
    chars[at..at + n.len()] == n[..]
}

fn is_local_char(c: char) -> bool {
    c.is_alphanumeric() || "._%+-'^&/".contains(c)
}

fn scan_local_part(chars: &[char], at: usize) -> usize {
    let mut n = 0;
    let mut i = at;
    while i > 0 && is_local_char(chars[i - 1]) {
        n += 1;
        i -= 1;
    }
    n
}

fn scan_domain(chars: &[char], at: usize) -> usize {
    let mut i = at;
    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '.' || chars[i] == '-') {
        i += 1;
    }
    i - at
}

fn scan_url(chars: &[char], at: usize) -> usize {
    let mut i = at;
    while i < chars.len() && !chars[i].is_whitespace() {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_offsets() {
        let m = RegexLite::email();
        let hits = m.find_all("contact john.doe@example.com now");
        assert_eq!(hits, vec![(8, 28)]);
    }

    #[test]
    fn url_offsets() {
        let m = RegexLite::url();
        let hits = m.find_all("see https://example.org/x here");
        assert_eq!(hits, vec![(4, 25)]);
    }
}

impl Lexicon {
    /// `Lexicon.tokenPositionsPersonTitle(List<LayoutToken>)`
    pub fn token_positions_person_title(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.person_title_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }

    /// `Lexicon.tokenPositionsPersonSuffix(List<LayoutToken>)`
    pub fn token_positions_person_suffix(
        &self,
        tokens: &[crate::layout::LayoutToken],
    ) -> Vec<OffsetPosition> {
        self.person_suffix_matcher
            .as_ref()
            .map(|matcher| matcher.match_layout_tokens(tokens))
            .unwrap_or_default()
    }
}
