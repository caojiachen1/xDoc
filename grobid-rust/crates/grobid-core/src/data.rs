//! Data model shared by the parsers.
//!
//! Ported from `org.grobid.core.data.*`. These are plain carriers in Java too —
//! the logic lives in the parsers and in `TEIFormatter` — so the port keeps the
//! field set and the few constructors/derivations that other classes call.

use serde::{Deserialize, Serialize};

use crate::layout::{BoundingBox, LayoutToken};

fn is_blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// `org.grobid.core.data.Date`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Date {
    /// Day as printed, e.g. "12" or "1st".
    pub day: Option<String>,
    /// Month as printed, e.g. "March".
    pub month: Option<String>,
    /// Four digit year when recognised.
    pub year: Option<String>,
    /// Verbatim string the date was parsed from.
    pub raw_date: Option<String>,
    /// Normalised form the parsers fill in, `yyyy-mm-dd` where possible.
    pub normalized: Option<String>,
}

impl Date {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Date.toISOString` for the TEI `when` attribute.
    pub fn to_iso_string(&self) -> String {
        let year = self.year.as_deref().and_then(|v| v.parse::<i32>().ok());
        let month = self
            .month
            .as_deref()
            .and_then(|value| {
                value.parse::<i32>().ok().or_else(|| {
                    let lower = value.trim().to_lowercase();
                    let short = lower.get(..3).unwrap_or(&lower);
                    Some(match short {
                        "jan" => 1,
                        "feb" => 2,
                        "mar" => 3,
                        "apr" => 4,
                        "may" => 5,
                        "jun" => 6,
                        "jul" => 7,
                        "aug" => 8,
                        "sep" => 9,
                        "oct" => 10,
                        "nov" => 11,
                        "dec" => 12,
                        _ => -1,
                    })
                })
            })
            .filter(|v| *v >= 1 && *v <= 12);
        let day = self
            .day
            .as_deref()
            .and_then(|v| v.parse::<i32>().ok())
            .filter(|v| *v >= 1 && *v <= 31);
        match (year, month, day) {
            (Some(y), Some(m), Some(d)) => format!("{y:04}-{m:02}-{d:02}"),
            (Some(y), Some(m), None) => format!("{y:04}-{m:02}"),
            (Some(y), None, _) => format!("{y:04}"),
            _ => self.normalized.clone().unwrap_or_default(),
        }
    }

    /// `Date.isNotNull`: a date is usable as soon as one component is present.
    pub fn is_not_null(&self) -> bool {
        !is_blank(self.day.as_deref().unwrap_or(""))
            || !is_blank(self.month.as_deref().unwrap_or(""))
            || !is_blank(self.year.as_deref().unwrap_or(""))
            || !is_blank(self.raw_date.as_deref().unwrap_or(""))
    }

    /// `Date.toString`: joins whatever components exist with `-`, values as-is.
    pub fn to_text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(year) = self.year.as_deref().filter(|s| !s.is_empty()) {
            parts.push(year.to_string());
        }
        if let Some(month) = self.month.as_deref().filter(|s| !s.is_empty()) {
            parts.push(format!("{month}"));
        }
        if let Some(day) = self.day.as_deref().filter(|s| !s.is_empty()) {
            parts.push(day.to_string());
        }
        if parts.is_empty() {
            return String::new();
        }
        // Java prints yyyy-mm-dd when the components are numeric, and the raw
        // string otherwise; the parsers only consume the numeric shape.
        if parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit() || c == '-')) {
            let mut out = String::new();
            if let Some(year) = &self.year {
                out.push_str(year);
            }
            if let Some(month) = &self.month {
                if !out.is_empty() {
                    out.push('-');
                }
                out.push_str(&format!("{:0>2}", month));
            }
            if let Some(day) = &self.day {
                if !out.is_empty() {
                    out.push('-');
                }
                out.push_str(&format!("{:0>2}", day));
            }
            return out;
        }
        parts.join("-")
    }

    /// `Date.fromString`: split a printed date into components, without any
    /// month-name mapping (that lives in `DateParser`).
    pub fn from_string(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut date = Date::new();
        date.raw_date = Some(trimmed.to_string());
        let fields: Vec<&str> = trimmed
            .split(|c: char| c == '-' || c == '/' || c.is_whitespace())
            .filter(|f| !f.is_empty())
            .collect();
        for field in fields {
            let digits = field.chars().filter(|c| c.is_ascii_digit()).count();
            if digits == 4 && date.year.is_none() {
                date.year = Some(field.to_string());
            } else if digits <= 2 && digit_only(field) {
                if date.day.is_none() {
                    date.day = Some(field.to_string());
                } else if date.month.is_none() {
                    date.month = Some(field.to_string());
                }
            } else if date.month.is_none() {
                date.month = Some(field.to_string());
            }
        }
        Some(date)
    }
}

fn digit_only(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit())
}

/// `org.grobid.core.data.Location` — one address component chain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub institution: Option<String>,
    pub department: Option<String>,
    pub laboratory: Option<String>,
    pub address: Option<String>,
    pub postcode: Option<String>,
    pub postbox: Option<String>,
    pub city: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub region: Option<String>,
    pub settlement: Option<String>,
    pub latitude: Option<String>,
    pub longitude: Option<String>,
}

impl Location {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_not_null(&self) -> bool {
        [
            &self.institution,
            &self.department,
            &self.laboratory,
            &self.address,
            &self.postcode,
            &self.city,
            &self.country,
            &self.region,
            &self.settlement,
        ]
        .iter()
        .any(|field| field.as_deref().map(|v| !is_blank(v)).unwrap_or(false))
    }

    /// `Location.toString`: the same field order `TEIFormatter` walks.
    pub fn to_text(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        for field in [
            &self.institution,
            &self.department,
            &self.laboratory,
            &self.address,
            &self.postcode,
            &self.city,
            &self.region,
            &self.country,
        ] {
            if let Some(value) = field.as_deref() {
                if !is_blank(value) {
                    parts.push(value);
                }
            }
        }
        parts.join(", ")
    }
}

/// `org.grobid.core.data.Affiliation` — flat affiliation + address record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Affiliation {
    pub acronym: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    /// Additional institutions; every added value is a separate entry.
    pub institutions: Option<Vec<String>>,
    pub departments: Option<Vec<String>>,
    pub laboratories: Option<Vec<String>>,
    pub country: Option<String>,
    pub post_code: Option<String>,
    pub post_box: Option<String>,
    pub region: Option<String>,
    pub settlement: Option<String>,
    pub addr_line: Option<String>,
    pub marker: Option<String>,
    pub address_string: Option<String>,
    pub affiliation_string: Option<String>,
    /// Raw affiliation text excluding the marker.
    pub raw_affiliation_string: Option<String>,
    pub fail_affiliation: bool,
    pub is_infrastructure: bool,
    #[serde(skip)]
    pub layout_tokens: Vec<crate::layout::LayoutToken>,
    #[serde(skip)]
    pub labeled_tokens: std::collections::BTreeMap<String, Vec<crate::layout::LayoutToken>>,
    pub key: Option<String>,
}

impl Affiliation {
    pub fn new() -> Self {
        Self {
            fail_affiliation: true,
            ..Self::default()
        }
    }

    /// `Affiliation.isNotNull`.
    pub fn is_not_null(&self) -> bool {
        !(self.departments.is_none()
            && self.institutions.is_none()
            && self.laboratories.is_none()
            && self.country.is_none()
            && self.post_code.is_none()
            && self.post_box.is_none()
            && self.region.is_none()
            && self.settlement.is_none()
            && self.addr_line.is_none()
            && self.affiliation_string.is_none()
            && self.raw_affiliation_string.is_none()
            && self.address_string.is_none())
    }

    /// `Affiliation.hasAddress`.
    pub fn has_address(&self) -> bool {
        self.country.is_some()
            || self.post_code.is_some()
            || self.post_box.is_some()
            || self.settlement.is_some()
            || self.addr_line.is_some()
            || self.region.is_some()
            || self.address_string.is_some()
    }

    pub fn add_institution(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.institutions
            .get_or_insert_with(Vec::new)
            .push(crate::unicode::clean_field(&value, true).unwrap_or_default());
    }

    pub fn add_department(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.departments
            .get_or_insert_with(Vec::new)
            .push(crate::unicode::clean_field(&value, true).unwrap_or_default());
    }

    pub fn add_laboratory(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.laboratories
            .get_or_insert_with(Vec::new)
            .push(crate::unicode::clean_field(&value, true).unwrap_or_default());
    }

    pub fn append_layout_tokens(&mut self, tokens: &[crate::layout::LayoutToken]) {
        self.layout_tokens.extend_from_slice(tokens);
    }

    /// `Affiliation.addLabeledResult` — appends under the label name.
    pub fn add_labeled_result(&mut self, label: &str, tokens: &[crate::layout::LayoutToken]) {
        self.labeled_tokens
            .entry(label.to_string())
            .or_default()
            .extend_from_slice(tokens);
    }

    /// Copy constructor used by `cloneAffiliationContent`; list fields are copied
    /// so later mutation cannot leak into the source record.
    pub fn clone_content(&self) -> Self {
        self.clone()
    }
}

/// `org.grobid.core.data.Person`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub first_name: Option<String>,
    pub middle_name: Option<String>,
    pub last_name: Option<String>,
    pub suffix: Option<String>,
    pub title: Option<String>,
    pub raw_name: Option<String>,
    pub email: Option<String>,
    pub orcid: Option<String>,
    pub affiliations: Vec<Affiliation>,
    /// `Person.markers` — affiliation markers as printed ("1", "2*").
    pub markers: Vec<String>,
    /// `Person.layoutTokens` — the tokens the name was built from.
    #[serde(skip)]
    pub layout_tokens: Vec<crate::layout::LayoutToken>,
}

impl Person {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Person.isNotNull`.
    pub fn is_not_null(&self) -> bool {
        [&self.first_name, &self.last_name, &self.email]
            .iter()
            .any(|field| field.as_deref().map(|v| !is_blank(v)).unwrap_or(false))
    }

    /// `Person.isValid`.
    pub fn is_valid(&self) -> bool {
        self.last_name.is_some() || self.raw_name.is_some()
    }

    /// `Person.toTEI` prints "first middle last, suffix".
    pub fn full_name(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        for field in [&self.first_name, &self.middle_name, &self.last_name] {
            if let Some(value) = field.as_deref() {
                if !is_blank(value) {
                    parts.push(value);
                }
            }
        }
        let mut name = parts.join(" ");
        if let Some(suffix) = self.suffix.as_deref() {
            if !is_blank(suffix) {
                if !name.is_empty() {
                    name.push_str(", ");
                }
                name.push_str(suffix);
            }
        }
        name
    }

    /// `Person.notNull` — unlike `isNotNull`, only the four name fields count.
    pub fn not_null(&self) -> bool {
        self.first_name.is_some()
            || self.middle_name.is_some()
            || self.last_name.is_some()
            || self.title.is_some()
    }

    /// `Person.addMarker` — markers are stored without spaces.
    pub fn add_marker(&mut self, marker: &str) {
        self.markers.push(marker.replace(' ', ""));
    }

    /// `Person.addAffiliation` — an author never holds the same affiliation twice.
    pub fn add_affiliation(&mut self, affiliation: &Affiliation) {
        if !self.affiliations.contains(affiliation) {
            self.affiliations.push(affiliation.clone());
        }
    }

    pub fn append_layout_tokens(&mut self, tokens: &[crate::layout::LayoutToken]) {
        self.layout_tokens.extend_from_slice(tokens);
    }

    /// `Person.normalizeName` — split a two-letter all-caps first name into
    /// first+middle initial, then title-case every component.
    pub fn normalize_name(&mut self) {
        const NAME_DELIMITERS: &str = "-.,;:/_ ";
        if self.middle_name.is_none()
            && self
                .first_name
                .as_deref()
                .map(|name| name.chars().count() == 2 && crate::unicode::is_all_upper_case(name))
                .unwrap_or(false)
        {
            let first = self.first_name.clone().unwrap();
            let chars: Vec<char> = first.chars().collect();
            self.middle_name = Some(chars[1].to_string());
            self.first_name = Some(chars[0].to_string());
        }
        for field in [&mut self.first_name, &mut self.middle_name, &mut self.last_name] {
            if let Some(value) = field.as_deref() {
                *field = Some(crate::unicode::capitalize_fully(value, NAME_DELIMITERS));
            }
        }
    }
}

/// `org.grobid.core.data.BiblioItem` — bibliographic metadata of a header or a
/// reference. Field names mirror the Java class; string fields keep `Option` so
/// "absent" and "empty" stay distinguishable the way Java's null does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BiblioItem {
    pub tei_id: Option<String>,
    pub ordinal: Option<i32>,
    pub item: i32,
    pub isbn13: Option<String>,
    pub isbn10: Option<String>,
    pub title: Option<String>,
    pub publisher: Option<String>,
    pub nb_pages: i32,
    pub edition: Option<String>,
    pub language: Option<String>,
    pub subtitle: Option<String>,
    pub publication_date: Option<String>,
    pub normalized_publication_date: Option<Date>,
    pub editors: Option<String>,
    pub publisher_website: Option<String>,
    pub serie: Option<String>,
    pub issn: Option<String>,
    pub issne: Option<String>,
    pub volume: Option<String>,
    pub number: Option<String>,
    pub month: Option<String>,
    pub support_type: Option<String>,
    pub version: Option<String>,
    pub small_image_url: Option<String>,
    pub large_image_url: Option<String>,
    pub publisher_place: Option<String>,
    pub review: Option<String>,
    pub keywords: Option<Vec<String>>,
    pub subjects: Option<Vec<String>>,
    pub categories: Option<Vec<String>>,
    pub type_: Option<String>,
    pub type_description: Option<String>,
    pub book_type: Option<String>,
    pub doi: Option<String>,
    pub in_doi: Option<String>,
    pub arxiv_id: Option<String>,
    pub pmid: Option<String>,
    pub pmcid: Option<String>,
    pub pii: Option<String>,
    pub hal_id: Option<String>,
    pub ark: Option<String>,
    pub istex_id: Option<String>,
    pub abstract_: Option<String>,
    pub collaboration: Option<String>,
    pub document_type: Option<String>,
    pub authors: Option<String>,
    pub first_author_surname: Option<String>,
    pub location: Option<String>,
    pub book_title: Option<String>,
    pub serie_title: Option<String>,
    pub page_range: Option<String>,
    pub journal: Option<String>,
    pub volume_block: Option<String>,
    pub institution: Option<String>,
    pub note: Option<String>,
    pub funding: Option<String>,
    pub fundings: Vec<Funding>,
    pub affiliation: Option<String>,
    pub address: Option<String>,
    pub country: Option<String>,
    pub town: Option<String>,
    pub email: Option<String>,
    pub pubnum: Option<String>,
    pub keyword: Option<String>,
    pub phone: Option<String>,
    pub degree: Option<String>,
    pub web: Option<String>,
    pub issue: Option<String>,
    pub journal_abbrev: Option<String>,
    pub event: Option<String>,
    pub abstract_header: Option<String>,
    pub day: Option<String>,
    pub location_publisher: Option<String>,
    pub dedication: Option<String>,
    pub original_authors: Option<String>,
    pub original_editors: Option<String>,
    pub original_title: Option<String>,
    pub original_abstract: Option<String>,
    pub original_address: Option<String>,
    pub original_note: Option<String>,
    pub original_keyword: Option<String>,
    pub original_volume_block: Option<String>,
    pub original_journal: Option<String>,
    pub reference: Option<String>,
    pub full_authors: Option<Vec<Person>>,
    pub full_editors: Option<Vec<Person>>,
    pub full_affiliations: Option<Vec<Affiliation>>,
    pub discarded_pieces_tokens: Vec<Vec<crate::layout::LayoutToken>>,
    pub status: Option<String>,
    pub copyright: Option<String>,
    pub submission: Option<String>,
    pub availability_stmt: Option<String>,
    pub conflict_stmt: Option<String>,
    pub contribution_stmt: Option<String>,
    pub year: Option<String>,
    pub e_year: Option<String>,
    pub e_month: Option<String>,
    pub e_day: Option<String>,
    pub a_year: Option<String>,
    pub a_month: Option<String>,
    pub a_day: Option<String>,
    pub s_year: Option<String>,
    pub s_month: Option<String>,
    pub s_day: Option<String>,
    pub normalized_submission_date: Option<Date>,
    pub labeled_abstract: Option<String>,
    #[serde(skip)]
    pub abstract_tokens: Vec<crate::layout::LayoutToken>,
    pub uri: Option<String>,
    pub oa_url: Option<String>,
}

impl BiblioItem {
    pub fn new() -> Self {
        Self {
            item: -1,
            nb_pages: -1,
            ..Self::default()
        }
    }

    pub fn is_not_null(&self) -> bool {
        self.title.as_deref().map(|v| !is_blank(v)).unwrap_or(false)
            || self.authors.as_deref().map(|v| !is_blank(v)).unwrap_or(false)
            || self.doi.as_deref().map(|v| !is_blank(v)).unwrap_or(false)
    }

    /// `BiblioItem.getPageRange`.
    pub fn page_range(&self) -> Option<String> {
        self.page_range.clone()
    }

    /// `BiblioItem.setNoteOrConcatenateIfNotEmpty`.
    pub fn set_note_or_concatenate_if_not_empty(&mut self, note: &str) {
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.note.as_deref().map(is_blank).unwrap_or(true) {
            self.note = Some(note);
        } else {
            self.note = Some(format!("{} {note}", self.note.as_deref().unwrap_or("")));
        }
    }

    /// `BiblioItem.setVolumeBlock`.
    pub fn set_volume_block(&mut self, volume: &str) {
        self.volume_block = Some(volume.split_whitespace().collect::<Vec<_>>().join(" "));
    }

    /// `BiblioItem.postProcessVolumeBlock`: keep the leading number as volume
    /// and, when a second number sequence follows, use the middle part as issue.
    pub fn post_process_volume_block(&mut self) {
        let Some(volume) = self.volume_block.clone() else {
            return;
        };
        if volume.is_empty() {
            return;
        }
        let chars: Vec<char> = volume.chars().collect();
        let mut p = 0usize;
        while p < chars.len() && !chars[p].is_ascii_digit() {
            p += 1;
        }
        if p == chars.len() {
            return;
        }
        let mut i = p;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == chars.len() {
            self.volume_block = Some(chars[p..].iter().collect());
            return;
        }
        let res_volume: String = chars[p..i].iter().collect();
        let mut k = i;
        while k < chars.len() && !chars[k].is_ascii_digit() {
            k += 1;
        }
        if k == chars.len() {
            self.volume_block = Some(res_volume);
            return;
        }
        let mut j = k + 1;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        self.issue = Some(chars[i..j].iter().collect());
        self.volume_block = Some(res_volume);
    }

    /// `BiblioItem.cleanTitles`.
    pub fn clean_titles(&mut self) {
        if let Some(title) = self.title.take() {
            let mut cleaned = crate::unicode::clean_field(&title, false).unwrap_or_default();
            if cleaned.ends_with(" y") {
                cleaned.truncate(cleaned.len() - 2);
            }
            self.title = Some(cleaned);
        }
        if let Some(book_title) = self.book_title.take() {
            self.book_title = crate::unicode::clean_field(&book_title, false);
        }
    }

    /// `BiblioItem.checkIdentifier`: promotes a generic pubnum to DOI/arXiv/PMID.
    pub fn check_identifier(&mut self) {
        if self.pubnum.is_none() || self.doi.is_some() {
            return;
        }
        static DOI: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        static ARXIV: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let pubnum = self.pubnum.clone().unwrap_or_default();
        let doi = DOI.get_or_init(|| regex::Regex::new(r"(10\.\d{4,5}/[\S]+[^;,.\s])").unwrap());
        if doi.is_match(&pubnum) || doi.is_match(&pubnum.replace(' ', "")) {
            self.doi = Some(pubnum);
            self.pubnum = None;
            return;
        }
        let arxiv = ARXIV.get_or_init(|| {
            regex::Regex::new(
                r"(arXiv\s?(\.org)?\s?\:\s?\d{4}\s?\.\s?\d{4,5}(v\d+)?)|(arXiv\s?(\.org)?\s?\:\s?[ a-zA-Z\-\.]*\s?/\s?\d{7}(v\d+)?)",
            )
            .unwrap()
        });
        if arxiv.is_match(&pubnum) && self.arxiv_id.is_none() {
            self.arxiv_id = Some(
                crate::unicode::normalize_space(&pubnum)
                    .chars()
                    .filter(|c| *c != ' ')
                    .collect(),
            );
            self.pubnum = None;
        }

        let Some(pubnum) = self.pubnum.clone() else { return };
        if self.isbn13.is_none() && pubnum.to_lowercase().contains("isbn") {
            let cleaned = pubnum
                .replace("isbn", "")
                .replace("ISBN", "");
            let cleaned = crate::unicode::clean_field(&cleaned, true).unwrap_or_default();
            let len = cleaned.chars().count();
            if len == 10 {
                self.isbn10 = Some(cleaned);
            } else if len == 13 {
                self.isbn13 = Some(cleaned);
            }
            self.pubnum = None;
            return;
        }
        if self.issn.is_none() && pubnum.to_lowercase().contains("issn") {
            let cleaned = pubnum
                .replace("issn", "")
                .replace("ISSN", "");
            let cleaned = crate::unicode::clean_field(&cleaned, true).unwrap_or_default();
            self.issn = Some(cleaned);
            self.pubnum = None;
        }
    }

    /// `BiblioItem.postProcessPages` — expands abbreviated page ranges such as
    /// `433-8` into `433--438`.
    pub fn post_process_pages(&mut self) {
        let Some(range) = self.page_range.clone() else { return };
        static PAGE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let page = PAGE.get_or_init(|| regex::Regex::new(r"([A-Ze]?\d+[A-Z]?)").unwrap());
        let mut matches = page.find_iter(&range);
        let Some(first_match) = matches.next() else { return };
        let first_page = first_match.as_str().to_string();
        let begin_page = first_page.parse::<i32>().ok().unwrap_or_else(|| {
            first_page
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<i32>()
                .unwrap_or(-1)
        });
        if begin_page != -1 && first_page.chars().all(|c| c.is_ascii_digit()) {
            self.page_range = Some(begin_page.to_string());
        } else {
            self.page_range = Some(first_page.clone());
        }

        let Some(last_match) = matches.next() else { return };
        let last_page = last_match.as_str().to_string();
        let mut last_page = last_page.clone();
        let end_page = last_page.parse::<i32>().ok().unwrap_or_else(|| {
            last_page
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<i32>()
                .unwrap_or(-1)
        });
        let mut alpha_prefix_end: Option<char> = None;
        let mut alpha_postfix_end: Option<char> = None;
        if last_page.parse::<i32>().is_err() {
            if let Some(first) = last_page.chars().next() {
                if first.is_ascii_uppercase() || first == 'e' {
                    alpha_prefix_end = Some(first);
                } else if let Some(last) = last_page.chars().last() {
                    if last.is_ascii_uppercase() {
                        alpha_postfix_end = Some(last);
                    }
                }
            }
        }

        if end_page != -1 && end_page < begin_page {
            if end_page >= 50 {
                let upper = first_page.len().saturating_sub(last_page.len());
                if upper > 0 && upper < first_page.len() {
                    last_page = format!("{}{}", &first_page[..upper], last_page);
                }
                self.page_range = Some(format!("{}--{}", self.page_range.as_deref().unwrap_or(""), last_page));
            } else {
                let mut end_page = end_page;
                if end_page < 10 {
                    let last_digit = begin_page % 10;
                    if end_page < last_digit {
                        end_page += begin_page;
                    } else {
                        end_page = begin_page - last_digit + end_page;
                    }
                } else if end_page < 50 {
                    let last_digit = begin_page % 100;
                    if end_page < last_digit {
                        end_page += begin_page;
                    } else {
                        end_page = begin_page - last_digit + end_page;
                    }
                }
                let suffix = if let Some(prefix) = alpha_prefix_end {
                    format!("{prefix}{end_page}")
                } else if let Some(postfix) = alpha_postfix_end {
                    format!("{end_page}{postfix}")
                } else {
                    end_page.to_string()
                };
                self.page_range = Some(format!("{}--{}", self.page_range.as_deref().unwrap_or(""), suffix));
            }
        } else if end_page != -1 {
            let suffix = if let Some(prefix) = alpha_prefix_end {
                format!("{prefix}{end_page}")
            } else if let Some(postfix) = alpha_postfix_end {
                format!("{end_page}{postfix}")
            } else {
                last_page
            };
            self.page_range = Some(format!("{}--{}", self.page_range.as_deref().unwrap_or(""), suffix));
        } else {
            self.page_range = Some(format!("{}--{}", self.page_range.as_deref().unwrap_or(""), last_page));
        }
    }
}

/// Reference type as `ReferenceSegmenterParser` labels it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ReferenceType {
    JournalArticle,
    ConferencePaper,
    Book,
    Thesis,
    Patent,
    Report,
    Web,
    Unknown,
}

impl Default for ReferenceType {
    fn default() -> Self {
        ReferenceType::Unknown
    }
}

/// `org.grobid.core.data.Funder`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Funder {
    pub full_name: Option<String>,
    #[serde(skip)]
    pub full_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub abbreviated_name: Option<String>,
    #[serde(skip)]
    pub abbreviated_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub doi: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub address: Option<String>,
    pub region: Option<String>,
    pub start_active_date: Option<Date>,
    pub end_active_date: Option<Date>,
    pub url: Option<String>,
    pub crossref_funder_type: Option<String>,
    #[serde(skip)]
    pub layout_tokens: Vec<crate::layout::LayoutToken>,
}

impl Funder {
    pub const PREFIX_FUNDERS: [(&'static str, &'static str); 5] = [
        ("ANR", "Agence Nationale de la Recherche"),
        ("NSF", "National Science Foundation"),
        ("NIH", "National Institutes of Health"),
        ("ERC", "European Research Council"),
        (
            "MEXT",
            "Ministry of Education, Culture, Sports, Science and Technology",
        ),
    ];

    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_with_name(full_name: impl Into<String>) -> Self {
        Self {
            full_name: Some(full_name.into()),
            ..Self::default()
        }
    }

    pub fn add_layout_tokens(&mut self, tokens: &[crate::layout::LayoutToken]) {
        self.layout_tokens.extend_from_slice(tokens);
    }

    /// `Funder.toTEI(int)`.
    pub fn to_tei(&self, indent: usize) -> String {
        let mut tei = String::new();
        tei.push_str(&"\t".repeat(indent));
        tei.push_str("<funder>\n");
        for (name, kind) in [
            (self.full_name.as_deref(), "full"),
            (self.abbreviated_name.as_deref(), "abbreviated"),
        ] {
            let Some(name) = name else { continue };
            tei.push_str(&"\t".repeat(indent + 1));
            tei.push_str(&format!(
                "<orgName type=\"{kind}\">{}</orgName>\n",
                crate::unicode::html_encode(name)
            ));
        }
        if let Some(doi) = self.doi.as_deref() {
            tei.push_str(&"\t".repeat(indent + 1));
            tei.push_str(&format!(
                "<idno type=\"DOI\" subtype=\"crossref\">{}</idno>\n",
                crate::unicode::html_encode(doi)
            ));
        }
        tei.push_str(&"\t".repeat(indent));
        tei.push_str("</funder>\n");
        tei
    }
}

/// `org.grobid.core.data.Funding`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Funding {
    pub funder: Option<Funder>,
    pub identifier: Option<String>,
    pub program_full_name: Option<String>,
    #[serde(skip)]
    pub program_full_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub program_abbreviated_name: Option<String>,
    #[serde(skip)]
    pub program_abbreviated_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub grant_number: Option<String>,
    #[serde(skip)]
    pub grant_number_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub grant_name: Option<String>,
    #[serde(skip)]
    pub grant_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub project_full_name: Option<String>,
    #[serde(skip)]
    pub project_full_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub project_abbreviated_name: Option<String>,
    #[serde(skip)]
    pub project_abbreviated_name_layout_tokens: Vec<crate::layout::LayoutToken>,
    pub url: Option<String>,
    #[serde(skip)]
    pub url_layout_tokens: Vec<crate::layout::LayoutToken>,
    #[serde(skip)]
    pub layout_tokens: Vec<crate::layout::LayoutToken>,
    pub start: Option<Date>,
    pub end: Option<Date>,
}

impl Funding {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_grant_number(&mut self, grant_number: Option<String>) {
        self.grant_number = grant_number.map(|value| value.replace("n˚", ""));
    }

    pub fn add_layout_tokens(&mut self, tokens: &[crate::layout::LayoutToken]) {
        self.layout_tokens.extend_from_slice(tokens);
    }

    pub fn is_valid(&self) -> bool {
        self.funder.is_some()
            || self.grant_number.is_some()
            || self.grant_name.is_some()
            || self.project_full_name.is_some()
            || self.project_abbreviated_name.is_some()
            || self.program_full_name.is_some()
            || self.program_abbreviated_name.is_some()
            || self.url.is_some()
    }

    pub fn is_non_empty_funding(&self) -> bool {
        self.grant_number.is_some()
            || self.grant_name.is_some()
            || self.project_full_name.is_some()
            || self.project_abbreviated_name.is_some()
            || self.program_full_name.is_some()
            || self.program_abbreviated_name.is_some()
            || self.url.is_some()
    }

    /// `Funding.toTEI(int)`.
    pub fn to_tei(&mut self, indent: usize) -> String {
        let mut tei = String::new();
        let local_type = if self.project_full_name.is_some()
            || self.project_abbreviated_name.is_some()
        {
            "funded-project"
        } else {
            "funding"
        };
        let identifier = self
            .identifier
            .get_or_insert_with(|| format!("_{}", &crate::utilities::get_key()[..7]));
        tei.push_str(&"\t".repeat(indent));
        tei.push_str(&format!(
            "<org type=\"{local_type}\" xml:id=\"{}\">\n",
            crate::unicode::html_encode(identifier)
        ));
        let fields = [
            (self.grant_number.as_deref(), "idno", "grant-number", None),
            (self.grant_name.as_deref(), "orgName", "grant-name", None),
            (
                self.project_full_name.as_deref(),
                "orgName",
                "project",
                Some("full"),
            ),
            (
                self.project_abbreviated_name.as_deref(),
                "orgName",
                "project",
                Some("abbreviated"),
            ),
            (
                self.program_full_name.as_deref(),
                "orgName",
                "program",
                Some("full"),
            ),
            (
                self.program_abbreviated_name.as_deref(),
                "orgName",
                "program",
                Some("abbreviated"),
            ),
        ];
        for (value, element, kind, subtype) in fields {
            let Some(value) = value else { continue };
            tei.push_str(&"\t".repeat(indent + 1));
            tei.push_str(&format!("<{element} type=\"{kind}\""));
            if let Some(subtype) = subtype {
                tei.push_str(&format!(" subtype=\"{subtype}\""));
            }
            tei.push_str(&format!(
                ">{}</{element}>\n",
                crate::unicode::html_encode(value)
            ));
        }
        if let Some(url) = self.url.as_deref() {
            tei.push_str(&"\t".repeat(indent + 1));
            tei.push_str(&format!(
                "<ptr target=\"{}\" />\n",
                crate::unicode::html_encode(url)
            ));
        }
        for (date, kind) in [(self.start.as_ref(), "start"), (self.end.as_ref(), "end")] {
            let Some(date) = date else { continue };
            let when = date.to_iso_string();
            if when.is_empty() {
                continue;
            }
            tei.push_str(&"\t".repeat(indent + 1));
            tei.push_str(&format!(
                "<date type=\"{kind}\" when=\"{}\">{}</date>\n",
                crate::unicode::html_encode(&when),
                crate::unicode::html_encode(date.raw_date.as_deref().unwrap_or(&when))
            ));
        }
        tei.push_str(&"\t".repeat(indent));
        tei.push_str("</org>\n");
        tei
    }
}

/// `FundingAcknowledgmentParse`: the entity bundle returned by the parser.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FundingAcknowledgmentParse {
    pub fundings: Vec<Funding>,
    pub persons: Vec<Person>,
    pub affiliations: Vec<Affiliation>,
}

/// A `rs` annotation with its token span, the Rust counterpart of
/// `AnnotatedXMLElement`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FundingAnnotation {
    pub kind: String,
    pub subtype: Option<String>,
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// `org.grobid.core.data.Reference`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub biblio: BiblioItem,
    pub raw_reference: Option<String>,
    pub reference_type: ReferenceType,
}

impl Reference {
    pub fn new() -> Self {
        Self::default()
    }
}

/// `org.grobid.core.document.DocumentSource`: the PDF plus the ALTO derived from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocumentSource {
    pub path: String,
    pub md5: Option<String>,
    pub byte_size: i64,
    pub xml_file: Option<String>,
}

/// `org.grobid.core.data.Figure` — extraction carrier. TEI serialisation lives
/// in the formatter; the fields below are the ones the parsers and the
/// formatter read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Figure {
    pub caption: String,
    pub caption_layout_tokens: Vec<LayoutToken>,
    pub labeled_caption: Option<String>,
    pub header: String,
    pub content: String,
    pub label: String,
    pub id: Option<String>,
    pub uri: Option<String>,
    pub start: i32,
    pub end: i32,
    pub start_token: Option<LayoutToken>,
    pub end_token: Option<LayoutToken>,
    pub text_area: Vec<BoundingBox>,
    pub layout_tokens: Vec<LayoutToken>,
    pub discarded_pieces_tokens: Vec<Vec<LayoutToken>>,
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub block_ptrs: Vec<i32>,
}

impl Figure {
    pub fn new() -> Self {
        Self {
            start: -1,
            end: -1,
            page: -1,
            ..Default::default()
        }
    }

    /// `Figure.isCompleteForTEI()` — no graphic objects are materialised here,
    /// because pdfalto runs with `-noImage`.
    pub fn is_complete_for_tei(&self) -> bool {
        !self.header.trim().is_empty() || !self.caption.trim().is_empty()
    }

    pub fn append_header(&mut self, head: &str) {
        self.header.push_str(head);
    }

    pub fn append_caption(&mut self, caption: &str) {
        self.caption.push_str(caption);
    }

    pub fn append_caption_layout_tokens(&mut self, tokens: &[LayoutToken]) {
        self.caption_layout_tokens.extend_from_slice(tokens);
    }

    pub fn append_label(&mut self, label: &str) {
        self.label.push_str(label);
    }

    pub fn append_content(&mut self, content: &str) {
        self.content.push_str(content);
    }

    pub fn add_discarded_piece_tokens(&mut self, tokens: Vec<LayoutToken>) {
        self.discarded_pieces_tokens.push(tokens);
    }

    pub fn add_layout_tokens(&mut self, tokens: &[LayoutToken]) {
        self.layout_tokens.extend_from_slice(tokens);
    }

    /// `Figure.setId()` — id derived from the cleaned label.
    pub fn set_id_from_label(&mut self) {
        self.id = crate::unicode::clean_field(&self.label, false);
    }
}

/// `org.grobid.core.data.Table` — a figure with a note and description tokens.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Table {
    #[serde(flatten)]
    pub figure: Figure,
    pub content_tokens: Vec<LayoutToken>,
    pub full_description_tokens: Vec<LayoutToken>,
    pub good_table: bool,
    pub note: String,
    pub note_layout_tokens: Vec<LayoutToken>,
    pub labeled_note: Option<String>,
}

impl Table {
    pub fn new() -> Self {
        Self {
            good_table: true,
            ..Default::default()
        }
    }

    pub fn is_complete_for_tei(&self) -> bool {
        !self.figure.header.is_empty() && !self.figure.caption.is_empty()
    }

    pub fn append_note(&mut self, note: &str) {
        self.note.push_str(note);
    }

    /// `Table.firstCheck` / `Table.validateTable`.
    pub fn first_check(&mut self) -> bool {
        let blank = |value: &str| value.trim().is_empty();
        if blank(&self.figure.label)
            || blank(&self.figure.header)
            || blank(&self.figure.content)
        {
            self.good_table = false;
            return false;
        }
        if self.figure.label.trim().parse::<i32>().is_err() {
            self.good_table = false;
            return false;
        }
        if !self.figure.header.to_lowercase().starts_with("tab") {
            self.good_table = false;
            return false;
        }
        true
    }

    /// `Table.secondCheck` / `Table.badTableAdvancedCheck`.
    pub fn second_check(&mut self) -> bool {
        let Some(content_box) = crate::layout::BoundingBox::calculate_one_box(&self.content_tokens)
        else {
            self.good_table = false;
            return false;
        };
        let Some(desc_box) =
            crate::layout::BoundingBox::calculate_one_box(&self.full_description_tokens)
        else {
            self.good_table = false;
            return false;
        };
        let bad = content_box.page != desc_box.page
            || content_box.intersect(&desc_box)
            || desc_box.width * desc_box.height > content_box.width * content_box.height
            || content_box.height < 40.0
            || content_box.width < 100.0
            || self.content_tokens.len() < 10
            || self.full_description_tokens.len() < 5;
        if bad {
            self.good_table = false;
            return false;
        }
        true
    }

    pub fn add_all_note_layout_tokens(&mut self, tokens: &[LayoutToken]) {
        self.note_layout_tokens.extend_from_slice(tokens);
    }
}

/// `org.grobid.core.data.Equation`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Equation {
    pub content: String,
    pub label: String,
    pub id: Option<String>,
    pub text_area: Vec<BoundingBox>,
    pub layout_tokens: Vec<LayoutToken>,
    pub content_tokens: Vec<LayoutToken>,
    pub label_tokens: Vec<LayoutToken>,
}

impl Equation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn append_content(&mut self, content: &str) {
        self.content.push_str(content);
    }

    pub fn append_label(&mut self, label: &str) {
        self.label.push_str(label);
    }

    pub fn add_layout_tokens(&mut self, tokens: &[LayoutToken]) {
        self.layout_tokens.extend_from_slice(tokens);
    }

    pub fn set_id_from_label(&mut self) {
        self.id = crate::unicode::clean_field(&self.label, false);
    }

    pub fn start(&self) -> i32 {
        self.layout_tokens.first().map(|t| t.offset).unwrap_or(-1)
    }

    pub fn end(&self) -> i32 {
        self.layout_tokens.last().map(|t| t.offset).unwrap_or(-1)
    }

    /// `Equation.toTEIElement`.
    pub fn to_tei(&self) -> Option<String> {
        if self.content.is_empty() {
            return None;
        }
        let mut out = String::from("<formula");
        if let Some(id) = self.id.as_deref() {
            out.push_str(&format!(" xml:id=\"formula_{id}\""));
        }
        out.push('>');
        out.push_str(&crate::unicode::xml_encode(
            crate::unicode::normalize_space(&self.content).trim(),
        ));
        if !self.label.is_empty() {
            out.push_str(&format!(
                "<label>{}</label>",
                crate::unicode::xml_encode(crate::unicode::normalize_space(&self.label).trim())
            ));
        }
        out.push_str("</formula>");
        Some(out)
    }
}

impl DocumentSource {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            md5: None,
            byte_size: 0,
            xml_file: None,
        }
    }
}

/// `org.grobid.core.data.Metadata` — PDF metadata.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub modification_date: Option<String>,
    pub pages: Option<String>,
}

/// `org.grobid.core.data.PDFAnnotation`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PdfAnnotation {
    pub page: i32,
    pub id: Option<String>,
    pub kind: Option<String>,
    pub content: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// `org.grobid.core.document.DocumentNode` — PDF outline entry.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DocumentNode {
    pub label: Option<String>,
    pub destination: Option<String>,
    pub children: Vec<DocumentNode>,
}

/// `ST36SaxParser` result: NPL / patent reference counts and reference text.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct St36Result {
    pub nb_npl_ref: i32,
    pub nb_patent_ref: i32,
    pub ref_text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_prints_numeric_components_zero_padded() {
        let mut date = Date::new();
        date.year = Some("2024".into());
        date.month = Some("3".into());
        date.day = Some("7".into());
        assert_eq!(date.to_text(), "2024-03-07");
    }

    #[test]
    fn date_keeps_printed_month_names() {
        let mut date = Date::new();
        date.year = Some("2024".into());
        date.month = Some("March".into());
        assert_eq!(date.to_text(), "2024-March");
    }

    #[test]
    fn person_name_joins_suffix() {
        let mut person = Person::new();
        person.first_name = Some("Ada".into());
        person.last_name = Some("Lovelace".into());
        person.suffix = Some("Jr".into());
        assert_eq!(person.full_name(), "Ada Lovelace, Jr");
    }

    #[test]
    fn funder_tei_uses_full_and_abbreviated_names() {
        let mut funder = Funder::new_with_name("National Science Foundation");
        funder.abbreviated_name = Some("NSF".into());
        assert_eq!(
            funder.to_tei(2),
            "\t\t<funder>\n\t\t\t<orgName type=\"full\">National Science Foundation</orgName>\n\
             \t\t\t<orgName type=\"abbreviated\">NSF</orgName>\n\t\t</funder>\n"
        );
    }

    #[test]
    fn funding_tei_emits_grant_number_and_program() {
        let mut funding = Funding::new();
        funding.identifier = Some("_abc".into());
        funding.grant_number = Some("123".into());
        funding.program_full_name = Some("Program".into());
        let tei = funding.to_tei(1);
        assert!(tei.contains("<org type=\"funding\" xml:id=\"_abc\">"));
        assert!(tei.contains("<idno type=\"grant-number\">123</idno>"));
        assert!(tei.contains("<orgName type=\"program\" subtype=\"full\">Program</orgName>"));
    }

    #[test]
    fn location_text_skips_empty_fields() {
        let mut location = Location::new();
        location.institution = Some("ETH".into());
        location.city = Some("Zurich".into());
        location.department = Some("  ".into());
        assert_eq!(location.to_text(), "ETH, Zurich");
        assert!(location.is_not_null());
    }

    #[test]
    fn page_range_is_cleaned_before_post_processing() {
        let mut biblio = BiblioItem::new();
        biblio.page_range = Some("433-8".to_string());
        biblio.post_process_pages();
        assert_eq!(biblio.page_range(), Some("433--438".to_string()));

        let mut biblio = BiblioItem::new();
        biblio.page_range = Some("361-372".to_string());
        biblio.post_process_pages();
        assert_eq!(biblio.page_range(), Some("361--372".to_string()));
    }
}
