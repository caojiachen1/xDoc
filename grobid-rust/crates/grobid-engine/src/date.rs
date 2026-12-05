//! `org.grobid.core.engines.DateParser`.
//!
//! The CRF labels tokens as year/month/day; the parser then groups them into
//! dates and maps month names (twelve language-spanning alternations in Java)
//! to numbers. Both halves are reproduced literally, including the quirks:
//! month matching is `find()`, so the anchored patterns behave slightly
//! differently from `matches()`, and a year below 20 becomes 2000+year.

use grobid_core::data::Date as CoreDate;
use grobid_core::layout::LayoutToken;
use grobid_core::lexicon::Lexicon;
use grobid_crf::CrfModel;
use regex::Regex;
use std::sync::OnceLock;

use crate::tokenization::{cluster, synchronize, TaggingTokenCluster};
use crate::vectors::add_features_date;

/// `org.grobid.core.data.Date` — the parser's working copy, with the numeric
/// fields Java keeps alongside the strings (`-1` for absent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParserDate {
    pub day: i32,
    pub month: i32,
    pub year: i32,
    pub day_string: Option<String>,
    pub month_string: Option<String>,
    pub year_string: Option<String>,
}

impl Default for ParserDate {
    fn default() -> Self {
        Self {
            day: -1,
            month: -1,
            year: -1,
            day_string: None,
            month_string: None,
            year_string: None,
        }
    }
}

impl ParserDate {
    /// `Date.isNotNull`
    pub fn is_not_null(&self) -> bool {
        self.day_string.is_some()
            || self.month_string.is_some()
            || self.year_string.is_some()
            || self.day != -1
            || self.month != -1
            || self.year != -1
    }
}

fn months() -> &'static [Regex; 12] {
    static MONTHS: OnceLock<[Regex; 12]> = OnceLock::new();
    MONTHS.get_or_init(|| {
        [
            Regex::new("([Jj]an$|[Jj]anuary$|[Jj]anvier$|[Jj]annewaori$|[Jj]anuar$|[Ee]nero$|[Jj]anuaro$|[Jj]anuari$|[Jj]aneiro$|[Gg]ennaio$|[Gg]en$|[Oo]cak$|[Jj]a$|(^1$)|(^01$)|(1月))").unwrap(),
            Regex::new("([Ff]eb$|[Ff]ebruary$|[Ff][eé]vrier$|[Ff]ebruar$|[Ff]ebrewaori$|[Ff]ebrero$|[Ff]evereiro$|[Ff]ebbraio$|[Ll]uty$|[Ss]tyczeń$|Ş$|ubat$|[Ff]e$|^2$|^02$|2月)").unwrap(),
            Regex::new("([Mm]ar$|[Mm]arch$|[Mm]ars$|[Mm]eert$|[Mm]ärz$|[Mm]arzo$|[Mm]arço$|[Mm]art$|[Mm]a$|[Mm]a$|^3$|^03$|3月)").unwrap(),
            Regex::new("([Aa]pr$|[Aa]br$|[Aa]vr$|[Aa]pril$|[Aa]vril$|[Aa]pril$|[Aa]prile$|[Aa]bril$|[Nn]isan$|[Aa]p$|^4$|^04$|4月)").unwrap(),
            Regex::new("([Mm]ay$|[Mm]ai$|[Mm]ay$|[Mm]ayıs$|[Mm]ei$|[Mm]aio$|[Mm]aggio$|[Mm]eie$|[Mm]a$|^5$|^05$|5月)").unwrap(),
            Regex::new("([Jj]un$|[Jj]une$|[Jj]uin$|[Jj]uni$|[Jj]unho$|[Gg]iugno$|[Hh]aziran$|^6$|^06$|6月)").unwrap(),
            Regex::new("([Jj]ul$|[Jj]uly$|[Jj]uillet$|[Jj]uli$|[Tt]emmuz$|[Ll]uglio$|[Jj]ulho$|^7$|^07$|7月)").unwrap(),
            Regex::new("([Aa]ug$|[Aa]ugust$|[Aa]o[uû]t$|[Aa]ugust$|[Aa]gosto$|[Aa]ugustus$|[Aa]ğustos$|^8$|^08$|8月)").unwrap(),
            Regex::new("([Ss]ep$|[Ss]ept$|[Ss]eptember$|[Ss]eptembre$|[Ss]eptember$|[Ss]ettembre$|[Ss]etembro$|[Ee]ylül$|^9$|^09$|9月)").unwrap(),
            Regex::new("([Oo]ct$|[Oo]cto$|[Oo]ctober$|[Oo]ctobre$|[Ee]kim$|[Oo]ktober$|[Oo]ttobre$|[Oo]utubro$|^10$|10月)").unwrap(),
            Regex::new("([Nn]ov$|[Nn]ovember$|[Nn]ovembre$|[Kk]asım$|[Nn]oviembre$|[Nn]ovembro$|^11$|11月)").unwrap(),
            Regex::new("([Dd]ec$|[Dd]ecember$|[Dd][eé]cembre$|[Dd]iciembre$|[Aa]ralık$|^12$|12月)").unwrap(),
        ]
    })
}

/// `Calendar.getInstance().getWeekYear() + 4` — the upper bound used for the
/// YYYYMMDD heuristic. Week-year versus calendar-year only matters in the last
/// days of December; the heuristic window is four years wide either way.
pub fn max_year() -> i32 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    civil_from_days(seconds.div_euclid(86_400)).0 + 4
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m as u32, d as u32)
}

fn digits_only(value: &str) -> String {
    value.chars().filter(|c| grobid_core::unicode::is_digit(*c)).collect()
}

/// `DateParser.normalize`
pub fn normalize(date: &ParserDate) -> ParserDate {
    let mut out = ParserDate::default();

    if let Some(raw) = date.day_string.as_deref().filter(|s| !s.trim().is_empty()) {
        let day_string = raw.trim();
        out.day_string = Some(day_string.to_string());
        if let Ok(day) = digits_only(day_string).parse::<i32>() {
            out.day = day;
        }
    }

    if let Some(raw) = date.month_string.as_deref().filter(|s| !s.trim().is_empty()) {
        let month = raw.trim();
        out.month_string = Some(month.to_string());
        for (index, pattern) in months().iter().enumerate() {
            if pattern.find(month).is_some() {
                out.month = index as i32 + 1;
                break;
            }
        }
    }

    if let Some(raw) = date.year_string.as_deref().filter(|s| !s.trim().is_empty()) {
        let year_string = raw.trim();
        out.year_string = Some(year_string.to_string());
        if let Ok(year) = digits_only(year_string).parse::<i32>() {
            let year = if (20..100).contains(&year) {
                year + 1900
            } else if (0..20).contains(&year) {
                year + 2000
            } else {
                year
            };
            out.year = year;
        }
    }

    // YYYYMMDD packed into the year field.
    let max = max_year();
    if date.day == -1
        && date.month == -1
        && date.year != -1
        && date.year > 19_000_000
        && date.year < max * 10_000 + 1231
    {
        let year_part = date.year / 10_000;
        if (1900..max).contains(&year_part) {
            let year_string = date.year.to_string();
            let month_string = &year_string[4..6];
            let day_string = &year_string[6..8];
            let day_part = day_string.parse::<i32>().unwrap_or(-1);
            let month_part = month_string.parse::<i32>().unwrap_or(-1);
            if day_part != -1 && month_part != -1 {
                if (0..32).contains(&day_part) && day_part > 0 && (0..13).contains(&month_part) && month_part > 0
                {
                    out.day = day_part;
                    out.day_string = Some(day_string.to_string());
                    out.month = month_part;
                    out.month_string = Some(month_string.to_string());
                    out.year = year_part;
                }
            }
        }
    }

    out
}

/// `DateParser.cleaning`
pub fn cleaning(original: &ParserDate) -> ParserDate {
    let mut validated = ParserDate::default();
    if original.day > -1 && original.day.to_string().len() < 3 {
        validated.day = original.day;
        validated.day_string = original.day_string.clone();
    }
    if original.month > -1 && original.month.to_string().len() < 3 {
        validated.month = original.month;
        validated.month_string = original.month_string.clone();
    }
    if original.year > -1 && original.year.to_string().len() < 5 {
        validated.year = original.year;
        validated.year_string = original.year_string.clone();
    }
    validated
}

/// `DateParser.normalizeAndClean`
pub fn normalize_and_clean(date: &ParserDate) -> ParserDate {
    cleaning(&normalize(date))
}

/// `TaggingLabel` name for a raw CRF label: the Java clusters compare labels
/// against `TaggingLabels.DATE_*`, whose values are the plain TEI-ish names.
fn is_date_year(label: &str) -> bool {
    label == "<year>" || label == "I-<year>" || label == "<I-year>"
}

fn is_date_month(label: &str) -> bool {
    label == "<month>" || label == "I-<month>" || label == "<I-month>"
}

fn is_date_day(label: &str) -> bool {
    label == "<day>" || label == "I-<day>" || label == "<I-day>"
}

/// `DateParser.resultExtraction`
pub fn result_extraction(result: &str, tokenizations: &[LayoutToken]) -> Vec<ParserDate> {
    let mut dates = Vec::new();
    let mut date = ParserDate::default();

    let clusters: Vec<TaggingTokenCluster> = cluster(&synchronize(result, tokenizations));
    for cluster in clusters {
        let cluster_text: String = cluster
            .containers
            .iter()
            .flat_map(|container| container.tokens.iter())
            .map(|token| token.t())
            .collect();
        let label = cluster.label.clone();

        if is_date_year(&label) {
            if date.year_string.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                if date.is_not_null() {
                    dates.push(normalize_and_clean(&date));
                    date = ParserDate::default();
                }
                date.year_string = Some(cluster_text);
            } else {
                date.year_string = Some(cluster_text);
            }
        } else if is_date_day(&label) {
            if date.day_string.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                if date.is_not_null() {
                    dates.push(normalize_and_clean(&date));
                    date = ParserDate::default();
                }
                date.day_string = Some(cluster_text);
            } else {
                date.day_string = Some(cluster_text);
            }
        } else if is_date_month(&label) {
            if date.month_string.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                if date.is_not_null() {
                    dates.push(normalize_and_clean(&date));
                    date = ParserDate::default();
                }
                date.month_string = Some(cluster_text);
            } else {
                date.month_string = Some(cluster_text);
            }
        }
    }

    if date.is_not_null() {
        dates.push(normalize_and_clean(&date));
    }
    dates
}

/// `DateParser.process(List<LayoutToken>)` up to the tagging call: build the
/// one-token-per-line feature input and the token list it came from.
pub fn prepare(tokens: &[LayoutToken]) -> (Vec<String>, Vec<LayoutToken>) {
    let mut lines = Vec::new();
    for token in tokens {
        let text = token.t();
        if text == " " || text == "\n" {
            continue;
        }
        let normalized = text.replace([' ', '\n'], "");
        lines.push(format!("{normalized} <date>"));
    }
    let tokenization = lines
        .iter()
        .map(|line| LayoutToken::new(line.split(' ').next().unwrap_or("")))
        .collect();
    (lines, tokenization)
}

/// `org.grobid.core.data.Date.compareTo` for the two parsed dates.
pub fn compare(left: &ParserDate, right: &ParserDate) -> i32 {
    if right.year == -1 {
        -1
    } else if left.year == -1 {
        1
    } else if left.year < right.year {
        -1
    } else if left.year > right.year {
        1
    } else if right.month == -1 {
        -1
    } else if left.month == -1 {
        1
    } else if left.month < right.month {
        -1
    } else if left.month > right.month {
        1
    } else if right.day == -1 {
        -1
    } else if left.day == -1 {
        1
    } else if left.day < right.day {
        -1
    } else if left.day > right.day {
        1
    } else {
        0
    }
}

/// Full `DateParser.process`, with the CRF model supplied by the caller.
pub fn process(
    tokens: &[LayoutToken],
    model: &CrfModel,
    lexicon: &Lexicon,
) -> Result<Vec<ParserDate>, String> {
    let (lines, tokenization) = prepare(tokens);
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let features = add_features_date(&lines, lexicon);
    let labelled = model.label(&features);
    Ok(result_extraction(&labelled, &tokenization))
}

/// Bridge to the shared data type used by header/TEI code.
pub fn to_core(date: &ParserDate) -> CoreDate {
    let mut normalized = String::new();
    if date.day != -1 {
        normalized.push_str(&format!("{}-", date.day));
    }
    if date.month != -1 {
        normalized.push_str(&format!("{}-", date.month));
    }
    if date.year != -1 {
        normalized.push_str(&date.year.to_string());
    }
    normalized.push_str(" / ");
    if let Some(day) = &date.day_string {
        normalized.push_str(&format!("{day}-"));
    }
    if let Some(month) = &date.month_string {
        normalized.push_str(&format!("{month}-"));
    }
    if let Some(year) = &date.year_string {
        normalized.push_str(year);
    }
    CoreDate {
        day: date.day_string.clone().or_else(|| (date.day != -1).then(|| date.day.to_string())),
        month: date
            .month_string
            .clone()
            .or_else(|| (date.month != -1).then(|| date.month.to_string())),
        year: date
            .year_string
            .clone()
            .or_else(|| (date.year != -1).then(|| date.year.to_string())),
        raw_date: None,
        normalized: Some(normalized),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(day: Option<&str>, month: Option<&str>, year: Option<&str>) -> ParserDate {
        ParserDate {
            day_string: day.map(str::to_string),
            month_string: month.map(str::to_string),
            year_string: year.map(str::to_string),
            ..ParserDate::default()
        }
    }

    #[test]
    fn normalizes_english_and_numeric_months() {
        assert_eq!(normalize(&date(None, Some("January"), None)).month, 1);
        assert_eq!(normalize(&date(None, Some("Dec"), None)).month, 12);
        assert_eq!(normalize(&date(None, Some("03"), None)).month, 3);
        assert_eq!(normalize(&date(None, Some("marzo"), None)).month, 3);
        assert_eq!(normalize(&date(None, Some("unknown"), None)).month, -1);
    }

    #[test]
    fn expands_two_digit_years() {
        assert_eq!(normalize(&date(None, None, Some("99"))).year, 1999);
        assert_eq!(normalize(&date(None, None, Some("19"))).year, 2019);
        assert_eq!(normalize(&date(None, None, Some("2024"))).year, 2024);
    }

    #[test]
    fn cleaning_drops_out_of_bound_components() {
        let cleaned = cleaning(&ParserDate {
            day: 123,
            month: 4,
            year: 20240,
            day_string: Some("123".into()),
            month_string: Some("April".into()),
            year_string: Some("20240".into()),
            ..ParserDate::default()
        });
        assert_eq!(cleaned.day, -1);
        assert_eq!(cleaned.month, 4);
        assert_eq!(cleaned.year, -1);
    }

    #[test]
    fn prepare_skips_separator_tokens() {
        let tokens = vec![
            LayoutToken::new("12"),
            LayoutToken::new(" "),
            LayoutToken::new("March"),
            LayoutToken::new("\n"),
            LayoutToken::new("2024"),
        ];
        let (lines, tokenization) = prepare(&tokens);
        assert_eq!(lines, vec!["12 <date>", "March <date>", "2024 <date>"]);
        assert_eq!(tokenization.len(), 3);
    }
}
