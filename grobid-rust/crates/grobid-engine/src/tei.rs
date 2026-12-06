//! `org.grobid.core.document.TEIFormatter` — header and body serialization.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use grobid_core::data::{Affiliation, BiblioItem, Date, Person};
use grobid_core::layout::Document;
use grobid_core::unicode::html_encode;

/// When set, serializer quirks of the Java 0.9.1 oracle are reproduced
/// byte-for-byte. The default profile fixes those quirks instead.
static JAVA_COMPAT: AtomicBool = AtomicBool::new(false);

pub fn set_java_compat(enabled: bool) {
    JAVA_COMPAT.store(enabled, Ordering::Relaxed);
}

pub fn java_compat() -> bool {
    JAVA_COMPAT.load(Ordering::Relaxed)
}

/// Whether the document's dominant citation marker is a superscript number.
/// Java uses this to reject marker clusters of the other shape; without it a
/// superscript `13` in a `[13]`-style paper becomes a spurious citation.
/// `0` = no dominant type (no constraint), `1` = superscript, `2` = other.
static SUPERSCRIPT_CITATIONS: AtomicU8 = AtomicU8::new(0);

pub fn set_superscript_citations(enabled: Option<bool>) {
    SUPERSCRIPT_CITATIONS.store(match enabled {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    }, Ordering::Relaxed);
}

fn superscript_policy() -> Option<bool> {
    match SUPERSCRIPT_CITATIONS.load(Ordering::Relaxed) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

pub const SCHEMA_XSD_LOCATION: &str =
    "https://raw.githubusercontent.com/kermitt2/grobid/master/grobid-home/schemas/xsd/Grobid.xsd";
pub const VERSION: &str = "0.9.1-SNAPSHOT";
pub const REVISION: &str = "0.9.0-21-g8ca258576";
const DEFAULT_PARAMETERS: &str = "startPage=-1, endPage=-1, consolidateCitations=0, consolidateHeader=0, consolidateFunders=0, includeRawAffiliations=false, includeRawCitations=false, includeRawCopyrights=false, generateTeiIds=false, generateTeiCoordinates=null, flavor=null, debugLabelingCollector=disabled";

/// `org.grobid.core.data.Note` as the body formatter needs it.
#[derive(Clone, Debug, Default)]
pub struct Note {
    pub label: Option<String>,
    pub text: String,
    pub tokens: Vec<grobid_core::layout::LayoutToken>,
    pub identifier: String,
    pub note_type: String,
    pub page: i32,
    pub labelled: Option<String>,
    pub rendered: String,
}

/// `TEIFormatter.getTeiNotes` / `makeNotes`: split a note zone into numbered
/// notes, consuming the leading number from the layout tokens.
pub fn build_notes(
    doc: &grobid_core::layout::Document,
    pieces: &[grobid_core::layout::DocumentPiece],
    note_type: &str,
    start_index: usize,
) -> Vec<Note> {
    let mut notes = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for piece in pieces {
        let mut tokens = Vec::new();
        for index in piece.left.token_doc_pos..=piece.right.token_doc_pos {
            if let Some(token) = doc.tokenizations.get(index) {
                tokens.push(token.clone());
            }
        }
        if tokens.is_empty() {
            continue;
        }
        let text = grobid_core::layout::Document::normalize_tokens_text(&tokens);
        if text.chars().count() < 6 || seen.contains(&text) {
            continue;
        }
        seen.push(text.clone());
        make_notes(tokens, &text, note_type, start_index + notes.len(), &mut notes);
    }
    for note in &mut notes {
        note.text = note.text.replace("- ", "");
    }
    notes
}

fn make_notes(
    tokens: Vec<grobid_core::layout::LayoutToken>,
    text: &str,
    note_type: &str,
    start_index: usize,
    notes: &mut Vec<Note>,
) {
    let mut label = None;
    let mut current_number = None;
    let mut rest = text.to_string();
    let mut label_group = String::new();
    if let Some((group, remainder)) = split_note_label(text) {
        label_group = group.clone();
        let number = group.replace('.', "");
        current_number = number.trim().parse::<i32>().ok();
        label = current_number.map(|number| number.to_string());
        rest = remainder;
    }

    let mut consumed = 0usize;
    let mut label_tokens = 0usize;
    let mut to_consume = label_group.clone();
    for token in &tokens {
        if consumed >= label_group.chars().count() {
            break;
        }
        if token.text.is_empty() {
            label_tokens += 1;
            continue;
        }
        if to_consume.starts_with(&token.text) {
            consumed += token.text.chars().count();
            to_consume = to_consume[token.text.len()..].to_string();
            label_tokens += 1;
        } else {
            break;
        }
    }
    let body_tokens = tokens[label_tokens.min(tokens.len())..].to_vec();
    let identifier = format!("{note_type}_{start_index}");
    notes.push(Note {
        label,
        text: rest.clone(),
        tokens: body_tokens.clone(),
        identifier,
        note_type: note_type.to_string(),
        page: body_tokens.first().map(|token| token.page).unwrap_or(-1),
        labelled: None,
        rendered: String::new(),
    });

    if let Some(number) = current_number {
        let mut next_label = format!(" {}", number + 1);
        if label_group.contains('.') {
            next_label.push('.');
        }
        if let Some(position) = rest.find(&next_label) {
            if let Some(note) = notes.last_mut() {
                note.text = rest[..position].to_string();
            }
            let prefix = rest[..position + 1].chars().count();
            let mut pos = 0usize;
            let mut previous = Vec::new();
            let mut next = Vec::new();
            for token in &body_tokens {
                if token.text.is_empty() {
                    continue;
                }
                pos += token.text.chars().count();
                if pos <= prefix {
                    previous.push(token.clone());
                } else {
                    next.push(token.clone());
                }
            }
            if let Some(note) = notes.last_mut() {
                note.tokens = previous;
            }
            let next_text = rest[position + 1..].to_string();
            if !next.is_empty() && !next_text.is_empty() {
                make_notes(next, &next_text, note_type, start_index + notes.len(), notes);
            }
        }
    }
}

fn split_note_label(text: &str) -> Option<(String, String)> {
    let mut chars = text.char_indices().peekable();
    let mut saw_digit = false;
    while let Some((index, ch)) = chars.peek().copied() {
        if ch.is_ascii_digit() {
            saw_digit = true;
            chars.next();
        } else if ch == '.' && saw_digit {
            chars.next();
            break;
        } else {
            break;
        }
    }
    if !saw_digit {
        return None;
    }
    let Some((space_index, space)) = chars.next() else {
        return None;
    };
    if !space.is_whitespace() {
        return None;
    }
    let group_end = space_index + space.len_utf8();
    Some((
        text[..group_end].to_string(),
        text[group_end..].to_string(),
    ))
}

fn write_notes(out: &mut String, notes: &[Note]) {
    for note in notes {
        if std::env::var_os("GROBID_TRACE_NOTES").is_some() {
            eprintln!("NOTE {} rendered={:?}", note.identifier, note.rendered);
        }
        out.push_str(&format!(
            "\t\t\t<note xmlns=\"http://www.tei-c.org/ns/1.0\" place=\"{}\"",
            xml_text(&note.note_type)
        ));
        if let Some(label) = &note.label {
            out.push_str(&format!(" n=\"{}\"", xml_text(label)));
        }
        out.push_str(&format!(
            " xml:id=\"{}\"><p>{}</p></note>\n",
            xml_text(&note.identifier),
            if note.rendered.is_empty() {
                xml_text(&note.text)
            } else {
                note.rendered.clone()
            }
        ));
    }
}

/// `TEIFormatter.toTEINote`: short-label the note tokens, then serialize text
/// clusters and resolve citation markers without adding spaces around the ref.
pub fn render_note(
    note: &Note,
    targets: &std::collections::HashMap<String, usize>,
) -> String {
    let Some(labelled) = note.labelled.as_deref() else {
        return xml_text(&note.text);
    };
    let mut out = String::new();
    for cluster in crate::tokenization::cluster_with_features(labelled, &note.tokens) {
        if std::env::var_os("GROBID_TRACE_NOTE_CLUSTER").is_some() {
            let text = grobid_core::layout::Document::normalize_tokens_text(&cluster.concat_tokens());
            eprintln!("NC {} {:?}", cluster.label, text);
        }
        if cluster.label == "<citation_marker>" {
            let text = grobid_core::layout::Document::normalize_tokens_text(&cluster.concat_tokens());
            emit_note_bibr(&mut out, &text, targets);
        } else {
            let text = grobid_core::layout::Document::normalize_tokens_text(&cluster.concat_tokens());
            out.push_str(&xml_text(&text));
        }
    }
    out
}

fn emit_note_bibr(
    out: &mut String,
    text: &str,
    targets: &std::collections::HashMap<String, usize>,
) {
    let mut rest = text.trim();
    while let Some(start) = rest.find('[') {
        let Some(end_rel) = rest[start..].find(']') else {
            break;
        };
        let end = start + end_rel + 1;
        let before = &rest[..start];
        if !before.is_empty() {
            out.push_str(&xml_text(before));
        }
        let marker = &rest[start..end];
        let inner = &rest[start + 1..end - 1];
        if let Some(target) = targets.get(inner) {
            out.push_str(&format!(
                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                target,
                xml_text(marker)
            ));
        } else {
            out.push_str(&xml_text(marker));
            out.push(' ');
        }
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        out.push_str(&xml_text(rest));
    }
}

fn tabs(out: &mut String, count: usize) {
    for _ in 0..count {
        out.push('\t');
    }
}

fn iso_now() -> String {
    // `java.text.SimpleDateFormat("yyyy-MM-dd'T'HH:mmZ")` in UTC.
    let now = time_now();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}+0000",
        now.0, now.1, now.2, now.3, now.4
    )
}

fn time_now() -> (i32, u32, u32, u32, u32) {
    // Avoid a chrono dependency: derive UTC from the Unix clock.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    (year, month, day, (rem / 3600) as u32, ((rem % 3600) / 60) as u32)
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m as u32, d as u32)
}

fn country_code(country: &str) -> Option<&'static str> {
    if let Some(code) = grobid_core::lexicon::lookup_country_code(country) {
        return Some(code);
    }
    let country = country.trim().to_lowercase();
    Some(match country.as_str() {
        "australia" => "AU",
        "austria" => "AT",
        "belgium" => "BE",
        "brazil" => "BR",
        "canada" => "CA",
        "china" => "CN",
        "czech republic" | "czechia" => "CZ",
        "denmark" => "DK",
        "egypt" => "EG",
        "finland" => "FI",
        "france" => "FR",
        "germany" | "bundesrepublik deutschland" => "DE",
        "greece" => "GR",
        "india" => "IN",
        "ireland" => "IE",
        "israel" => "IL",
        "italy" => "IT",
        "japan" => "JP",
        "mexico" | "méxico" | "mexico city" => "MX",
        "netherlands" | "the netherlands" => "NL",
        "new zealand" => "NZ",
        "norway" => "NO",
        "pakistan" => "PK",
        "poland" => "PL",
        "portugal" => "PT",
        "russia" => "RU",
        "saudi arabia" => "SA",
        "singapore" => "SG",
        "south korea" | "korea" => "KR",
        "spain" => "ES",
        "sweden" => "SE",
        "switzerland" => "CH",
        "taiwan" => "TW",
        "turkey" => "TR",
        "united kingdom" | "uk" | "great britain" => "GB",
        "united states" | "usa" | "united states of america" => "US",
        "yemen" => "YE",
        _ => return None,
    })
}

fn country_xml(country: &str) -> String {
    let encoded = html_encode(country);
    match country_code(country) {
        Some(code) => format!("<country key=\"{code}\">{encoded}</country>"),
        None => format!("<country>{encoded}</country>"),
    }
}

pub(crate) fn xml_text(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn dehyphenize_line_break(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '-' && chars.peek() == Some(&' ') {
            chars.next();
            if let Some(next) = chars.next() {
                if next.is_ascii_digit() {
                    out.push('-');
                    out.push(next);
                } else {
                    out.extend(next.to_lowercase());
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn clean_person_part(value: &str) -> &str {
    value
        .trim()
        .trim_matches(|ch: char| matches!(ch, ',' | ';' | ':' | '，' | '；' | '、' | '：' | '[' | ']'))
        .trim()
}

fn plausible_role_name(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 40 {
        return false;
    }
    value.chars().all(|ch| {
        ch.is_alphabetic() || ch.is_whitespace() || matches!(ch, '.' | '-' | '\'' | '’')
    })
}

pub fn plausible_person(person: &Person) -> bool {
    let name = [
        person.first_name.as_deref(),
        person.middle_name.as_deref(),
        person.last_name.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    if name.is_empty() {
        return false;
    }
    if name
        .chars()
        .any(|ch| matches!(ch, '，' | '。' | '；' | '：' | '、' | '×' | '+' | '=' | '@' | '[' | ']'))
    {
        return false;
    }
    if name.ends_with('-')
        || name
            .chars()
            .next()
            .map(|ch| matches!(ch, '，' | '。' | '；' | '：' | '、' | '-'))
            .unwrap_or(false)
    {
        return false;
    }
    if name.chars().any(|ch| ch.is_ascii_digit()) {
        return false;
    }
    if name.starts_with("U C ") {
        return false;
    }
    const INSTITUTION_WORDS: &[&str] = &[
        "university",
        "universit",
        "institute",
        "institution",
        "laboratory",
        "college",
        "school",
        "department",
        "research",
        "google",
        "microsoft",
        "corporation",
        "center",
        "centre",
        "berkeley",
        "ltd",
        "gmbh",
    ];
    let lower = name.to_ascii_lowercase();
    if INSTITUTION_WORDS
        .iter()
        .any(|word| lower.contains(word))
    {
        return false;
    }
    let cjk_count = name.chars().filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch)).count();
    if cjk_count > 4 {
        return false;
    }
    if name.split_whitespace().count() > 5 {
        return false;
    }
    !matches!(
        name.as_str(),
        "具有" | "且在" | "同时" | "以及" | "其中" | "因此" | "然而" | "此外" | "本文"
    )
}

fn person_xml(person: &Person) -> Option<String> {
    if person.first_name.is_none() && person.middle_name.is_none() && person.last_name.is_none() {
        return None;
    }
    if !java_compat() && !plausible_person(person) {
        return None;
    }
    let first = person.first_name.as_deref().filter(|s| !s.is_empty());
    let first = if java_compat() {
        first
    } else {
        first
            .map(clean_person_part)
            .filter(|value| !value.is_empty())
    };
    let middle = person.middle_name.as_deref().filter(|s| !s.is_empty());
    let middle = if java_compat() {
        middle
    } else {
        middle
            .map(clean_person_part)
            .filter(|value| !value.is_empty())
    };
    let last = person.last_name.as_deref().filter(|s| !s.is_empty());
    let last = if java_compat() {
        last
    } else {
        last.map(clean_person_part).filter(|value| !value.is_empty())
    };
    let mut out = String::new();
    out.push_str("<persName>");
    if let Some(title) = person
        .title
        .as_deref()
        .filter(|s| !s.is_empty())
        .filter(|s| java_compat() || plausible_role_name(s))
    {
        out.push_str(&format!("<roleName>{}</roleName>", xml_text(title)));
    }
    if let Some(first) = first {
        out.push_str(&format!(
            "<forename type=\"first\">{}</forename>",
            xml_text(first)
        ));
    }
    if let Some(middle) = middle {
        out.push_str(&format!(
            "<forename type=\"middle\">{}</forename>",
            xml_text(middle)
        ));
    }
    if let Some(last) = last {
        out.push_str(&format!(
            "<surname>{}</surname>",
            xml_text(&dehyphenize_line_break(last))
        ));
    }
    if let Some(suffix) = person.suffix.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!("<genName>{}</genName>", xml_text(suffix)));
    }
    out.push_str("</persName>");
    Some(out)
}

fn write_affiliation(out: &mut String, nb_tag: usize, affiliation: &Affiliation, counter: usize) {
    tabs(out, nb_tag);
    let key = affiliation
        .key
        .clone()
        .unwrap_or_else(|| format!("aff{counter}"));
    out.push_str(&format!("<affiliation key=\"{}\">\n", html_encode(&key)));
    if let Some(departments) = &affiliation.departments {
        if departments.len() == 1 {
            tabs(out, nb_tag + 1);
            out.push_str(&format!(
                "<orgName type=\"department\">{}</orgName>\n",
                html_encode(&departments[0])
            ));
        } else {
            for (index, department) in departments.iter().enumerate() {
                tabs(out, nb_tag + 1);
                out.push_str(&format!(
                    "<orgName type=\"department\" key=\"dep{}\">{}</orgName>\n",
                    index + 1,
                    html_encode(department)
                ));
            }
        }
    }
    if let Some(laboratories) = &affiliation.laboratories {
        if laboratories.len() == 1 {
            tabs(out, nb_tag + 1);
            out.push_str(&format!(
                "<orgName type=\"laboratory\">{}</orgName>\n",
                html_encode(&laboratories[0])
            ));
        } else {
            for (index, laboratory) in laboratories.iter().enumerate() {
                tabs(out, nb_tag + 1);
                out.push_str(&format!(
                    "<orgName type=\"laboratory\" key=\"lab{}\">{}</orgName>\n",
                    index + 1,
                    html_encode(laboratory)
                ));
            }
        }
    }
    if let Some(institutions) = &affiliation.institutions {
        if institutions.len() == 1 {
            tabs(out, nb_tag + 1);
            out.push_str(&format!(
                "<orgName type=\"institution\">{}</orgName>\n",
                html_encode(&institutions[0])
            ));
        } else {
            for (index, institution) in institutions.iter().enumerate() {
                tabs(out, nb_tag + 1);
                out.push_str(&format!(
                    "<orgName type=\"institution\" key=\"instit{}\">{}</orgName>\n",
                    index + 1,
                    html_encode(institution)
                ));
            }
        }
    }
    if affiliation.addr_line.is_some()
        || affiliation.post_box.is_some()
        || affiliation.post_code.is_some()
        || affiliation.settlement.is_some()
        || affiliation.region.is_some()
        || affiliation.country.is_some()
    {
        tabs(out, nb_tag + 1);
        out.push_str("<address>\n");
        if let Some(value) = affiliation.addr_line.as_deref() {
            tabs(out, nb_tag + 2);
            out.push_str(&format!("<addrLine>{}</addrLine>\n", html_encode(value)));
        }
        if let Some(value) = affiliation.post_box.as_deref() {
            tabs(out, nb_tag + 2);
            out.push_str(&format!("<postBox>{}</postBox>\n", html_encode(value)));
        }
        if let Some(value) = affiliation.post_code.as_deref() {
            tabs(out, nb_tag + 2);
            out.push_str(&format!("<postCode>{}</postCode>\n", html_encode(value)));
        }
        if let Some(value) = affiliation.settlement.as_deref() {
            tabs(out, nb_tag + 2);
            out.push_str(&format!("<settlement>{}</settlement>\n", html_encode(value)));
        }
        if let Some(value) = affiliation.region.as_deref() {
            tabs(out, nb_tag + 2);
            out.push_str(&format!("<region>{}</region>\n", html_encode(value)));
        }
        if let Some(value) = affiliation.country.as_deref() {
            tabs(out, nb_tag + 2);
            out.push_str("<country");
            if let Some(code) = country_code(value) {
                out.push_str(&format!(" key=\"{code}\""));
            }
            out.push_str(&format!(">{}</country>\n", html_encode(value)));
        }
        tabs(out, nb_tag + 1);
        out.push_str("</address>\n");
    }
    if !java_compat()
        && affiliation.departments.is_none()
        && affiliation.laboratories.is_none()
        && affiliation.institutions.is_none()
        && affiliation.addr_line.is_none()
        && affiliation.post_box.is_none()
        && affiliation.post_code.is_none()
        && affiliation.settlement.is_none()
        && affiliation.region.is_none()
        && affiliation.country.is_none()
    {
        if let Some(raw) = affiliation
            .affiliation_string
            .as_deref()
            .or(affiliation.raw_affiliation_string.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let raw = affiliation
                .marker
                .as_deref()
                .and_then(|marker| raw.strip_prefix(marker))
                .map(str::trim_start)
                .unwrap_or(raw);
            tabs(out, nb_tag + 1);
            out.push_str(&format!(
                "<orgName type=\"institution\">{}</orgName>\n",
                html_encode(raw)
            ));
        }
    }
    tabs(out, nb_tag);
    out.push_str("</affiliation>\n");
}

fn write_author_block(out: &mut String, biblio: &BiblioItem, nb_tag: usize) {
    let authors = biblio.full_authors.as_deref().unwrap_or(&[]);
    let contact = {
        let with_email: Vec<usize> = authors
            .iter()
            .enumerate()
            .filter(|(_, author)| author.email.is_some())
            .map(|(index, _)| index)
            .collect();
        if with_email.len() == 1 {
            Some(with_email[0])
        } else {
            None
        }
    };
    let mut aut_rank = 0usize;
    let mut affiliation_counter = 0usize;
    for author in authors {
        if let Some(last) = author.last_name.as_deref() {
            if last.len() < 2 {
                continue;
            }
        }
        if author.first_name.is_none() && author.middle_name.is_none() && author.last_name.is_none() {
            continue;
        }
        let person = person_xml(author);
        if !java_compat() && person.is_none() {
            continue;
        }
        tabs(out, nb_tag);
        if Some(aut_rank) == contact {
            out.push_str("<author role=\"corresp\">\n");
        } else {
            out.push_str("<author>\n");
        }
        tabs(out, nb_tag + 1);
        if let Some(person) = person {
            out.push_str(&person);
        }
        out.push('\n');
        if let Some(email) = author.email.as_deref() {
            tabs(out, nb_tag + 1);
            out.push_str(&format!("<email>{}</email>\n", html_encode(email)));
        }
        if let Some(orcid) = author.orcid.as_deref() {
            tabs(out, nb_tag + 1);
            out.push_str(&format!(
                "<idno type=\"ORCID\">{}</idno>\n",
                html_encode(orcid)
            ));
        }
        for affiliation in &author.affiliations {
            write_affiliation(out, nb_tag + 1, affiliation, affiliation_counter);
            affiliation_counter += 1;
        }
        tabs(out, nb_tag);
        out.push_str("</author>\n");
        aut_rank += 1;
    }

    for (index, affiliation) in biblio
        .full_affiliations
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        if affiliation.fail_affiliation {
            tabs(out, nb_tag);
            out.push_str("<author>\n");
            write_affiliation(out, nb_tag + 1, affiliation, index);
            tabs(out, nb_tag);
            out.push_str("</author>\n");
        }
    }
}

fn publication_when(biblio: &BiblioItem) -> Option<String> {
    if let Some(date) = &biblio.normalized_publication_date {
        let when = date.to_iso_string();
        if !when.is_empty() {
            return Some(when);
        }
    }
    let year = biblio.year.clone()?;
    let mut when = match year.len() {
        1 => format!("000{year}"),
        2 => format!("00{year}"),
        3 => format!("0{year}"),
        _ => year,
    };
    if let Some(month) = biblio.month.as_deref().filter(|s| !s.is_empty()) {
        if month.len() == 1 {
            when.push_str(&format!("-0{month}"));
        } else {
            when.push_str(&format!("-{month}"));
        }
        if let Some(day) = biblio.day.as_deref().filter(|s| !s.is_empty()) {
            if day.len() == 1 {
                when.push_str(&format!("-0{day}"));
            } else {
                when.push_str(&format!("-{day}"));
            }
        }
    }
    Some(when)
}

fn write_publication_stmt(out: &mut String, biblio: &BiblioItem) {
    let has_block = biblio.publisher.is_some()
        || biblio.publication_date.is_some()
        || biblio.normalized_publication_date.is_some();
    if !has_block {
        out.push_str("\t\t\t<publicationStmt>\n");
        out.push_str("\t\t\t\t<publisher/>\n");
        out.push_str("\t\t\t\t<availability status=\"unknown\"><licence/></availability>\n");
        out.push_str("\t\t\t</publicationStmt>\n");
        return;
    }
    out.push_str("\t\t\t<publicationStmt>\n");
    if let Some(publisher) = biblio.publisher.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t<publisher>{}</publisher>\n",
            html_encode(publisher)
        ));
    } else {
        out.push_str("\t\t\t\t<publisher/>\n");
    }
    out.push_str("\t\t\t\t<availability  status=\"unknown\">\n");
    out.push_str("\t\t\t\t\t<licence/>\n");
    out.push_str("\t\t\t\t</availability>\n");
    if let Some(when) = publication_when(biblio) {
        out.push_str(&format!(
            "\t\t\t\t<date type=\"published\" when=\"{when}\">"
        ));
        if let Some(publication) = biblio.publication_date.as_deref() {
            out.push_str(&html_encode(publication));
        } else {
            out.push_str(&when);
        }
        out.push_str("</date>\n");
    }
    out.push_str("\t\t\t</publicationStmt>\n");
}

fn write_monogr(out: &mut String, biblio: &BiblioItem) {
    let page_range = biblio.page_range.clone();
    let interesting = biblio.journal.is_some()
        || biblio.journal_abbrev.is_some()
        || biblio.issn.is_some()
        || biblio.issne.is_some()
        || biblio.publisher.is_some()
        || biblio.publication_date.is_some()
        || biblio.volume_block.is_some()
        || biblio.item >= 0;
    if !interesting {
        out.push_str("\t\t\t\t\t<monogr>\n");
        out.push_str("\t\t\t\t\t\t<imprint>\n");
        out.push_str("\t\t\t\t\t\t\t<date/>\n");
        out.push_str("\t\t\t\t\t\t</imprint>\n");
        out.push_str("\t\t\t\t\t</monogr>\n");
        return;
    }
    out.push_str("\t\t\t\t\t<monogr>\n");
    if let Some(journal) = biblio.journal.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t\t<title level=\"j\" type=\"main\">{}</title>\n",
            html_encode(journal)
        ));
    } else if let Some(book_title) = biblio.book_title.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t\t<title level=\"m\">{}</title>\n",
            html_encode(book_title)
        ));
    }
    if let Some(abbrev) = biblio.journal_abbrev.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t\t<title level=\"j\" type=\"abbrev\">{}</title>\n",
            html_encode(abbrev)
        ));
    }
    if let Some(issn) = biblio.issn.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t\t<idno type=\"ISSN\">{}</idno>\n",
            html_encode(issn)
        ));
    }
    if let Some(issne) = biblio.issne.as_deref() {
        if Some(issne) != biblio.issn.as_deref() {
            out.push_str(&format!(
                "\t\t\t\t\t\t<idno type=\"eISSN\">{}</idno>\n",
                html_encode(issne)
            ));
        }
    }
    let has_imprint = biblio.volume_block.is_some()
        || biblio.publication_date.is_some()
        || biblio.normalized_publication_date.is_some()
        || page_range.is_some()
        || biblio.issue.is_some()
        || biblio.publisher.is_some();
    if has_imprint {
        out.push_str("\t\t\t\t\t\t<imprint>\n");
        if let Some(publisher) = biblio.publisher.as_deref() {
            out.push_str(&format!(
                "\t\t\t\t\t\t\t<publisher>{}</publisher>\n",
                html_encode(publisher)
            ));
        }
        if let Some(volume) = biblio.volume_block.as_deref() {
            out.push_str(&format!(
                "\t\t\t\t\t\t\t<biblScope unit=\"volume\">{}</biblScope>\n",
                html_encode(&volume.replace(' ', ""))
            ));
        }
        if let Some(issue) = biblio.issue.as_deref() {
            out.push_str(&format!(
                "\t\t\t\t\t\t\t<biblScope unit=\"issue\">{}</biblScope>\n",
                html_encode(issue)
            ));
        }
        if let Some(range) = page_range {
            let parts: Vec<&str> = range.split("--").collect();
            if parts.len() == 2 {
                out.push_str(&format!(
                    "\t\t\t\t\t\t\t<biblScope unit=\"page\" from=\"{}\" to=\"{}\"/>\n",
                    html_encode(parts[0]),
                    html_encode(parts[1])
                ));
            } else {
                out.push_str(&format!(
                    "\t\t\t\t\t\t\t<biblScope unit=\"page\">{}</biblScope>\n",
                    html_encode(&range)
                ));
            }
        }
        if let Some(date) = &biblio.normalized_publication_date {
            let when = date.to_iso_string();
            if !when.is_empty() {
                if let Some(publication) = biblio.publication_date.as_deref() {
                    out.push_str(&format!(
                        "\t\t\t\t\t\t\t<date type=\"published\" when=\"{when}\">{}</date>\n",
                        html_encode(publication)
                    ));
                } else {
                    out.push_str(&format!(
                        "\t\t\t\t\t\t\t<date type=\"published\" when=\"{when}\" />\n"
                    ));
                }
            } else if let Some(publication) = biblio.publication_date.as_deref() {
                out.push_str(&format!(
                    "\t\t\t\t\t\t\t<date type=\"published\">{}</date>\n",
                    html_encode(publication)
                ));
            }
        } else if let Some(publication) = biblio.publication_date.as_deref() {
            out.push_str(&format!(
                "\t\t\t\t\t\t\t<date type=\"published\">{}</date>\n",
                html_encode(publication)
            ));
        }
        out.push_str("\t\t\t\t\t\t</imprint>\n");
    }
    out.push_str("\t\t\t\t\t</monogr>\n");
}

fn write_ids(out: &mut String, biblio: &BiblioItem) {
    for (field, kind) in [
        (&biblio.doi, "DOI"),
        (&biblio.hal_id, "halId"),
        (&biblio.arxiv_id, "arXiv"),
        (&biblio.pmid, "PMID"),
        (&biblio.pmcid, "PMCID"),
        (&biblio.pii, "PII"),
        (&biblio.ark, "ark"),
        (&biblio.istex_id, "istexId"),
    ] {
        if let Some(value) = field.as_deref().filter(|s| !s.is_empty()) {
            let mut value = value.to_string();
            if kind == "DOI" {
                let lower = value.to_lowercase();
                if lower.starts_with("http") {
                    if let Some(position) = lower.find("org/") {
                        value = value[position + 4..].trim().to_string();
                    }
                } else if let Some(position) = lower.find("doi.org/") {
                    value = value[position + 8..].trim().to_string();
                }
                loop {
                    let lower = value.to_lowercase();
                    let mut stripped_prefix = None;
                    for prefix in [
                        "https://doi.org/",
                        "http://doi.org/",
                        "https://dx.doi.org/",
                        "http://dx.doi.org/",
                        "https://www.doi.org/",
                        "http://www.doi.org/",
                    ] {
                        if lower.starts_with(prefix) {
                            stripped_prefix = Some(prefix.len());
                            break;
                        }
                    }
                    if let Some(length) = stripped_prefix {
                        value = value[length..].trim().to_string();
                    } else if let Some(stripped) = lower.strip_prefix("doi:") {
                        value = value[value.len() - stripped.len()..].trim().to_string();
                    } else if let Some(stripped) = lower.strip_prefix("doi ") {
                        value = value[value.len() - stripped.len()..].trim().to_string();
                    } else {
                        break;
                    }
                }
                if value.to_lowercase().ends_with(".xml") {
                    value = value[..value.len() - 4].to_string();
                }
            }
            out.push_str(&format!(
                "\t\t\t\t\t<idno type=\"{kind}\">{}</idno>\n",
                html_encode(&value)
            ));
        }
    }
    if let Some(url) = biblio.oa_url.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "\t\t\t\t\t<ptr type=\"open-access\" target=\"{}\" />\n",
            html_encode(url)
        ));
    }
}

fn write_keywords(out: &mut String, biblio: &BiblioItem) {
    if let Some(keywords) = &biblio.keywords {
        if !keywords.is_empty() {
            out.push_str("\t\t\t<textClass>\n");
            out.push_str("\t\t\t\t<keywords>\n");
            let last = keywords.len() - 1;
            for (index, keyword) in keywords.iter().enumerate() {
                let mut keyword = keyword.trim().to_string();
                if keyword.starts_with(':') {
                    keyword = keyword[1..].to_string();
                }
                if index == last && keyword.ends_with('.') {
                    keyword.pop();
                }
                out.push_str(&format!(
                    "\t\t\t\t\t<term>{}</term>\n",
                    html_encode(&keyword)
                ));
            }
            out.push_str("\t\t\t\t</keywords>\n");
            out.push_str("\t\t\t</textClass>\n");
        }
    } else if let Some(keyword) = biblio.keyword.as_deref() {
        out.push_str("\t\t\t<textClass>\n");
        out.push_str(&format!(
            "\t\t\t\t<keywords>{}</keywords>\n",
            html_encode(keyword)
        ));
        out.push_str("\t\t\t</textClass>\n");
    }
}

fn numeric_marker(marker: &str) -> Option<String> {
    let digits: String = marker
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then_some(digits)
}

fn parse_marker_numbers(inner: &str) -> Option<(Vec<String>, bool)> {
    let mut numbers = Vec::new();
    let mut ranged = false;
    let normalized = inner.replace(['–', '−'], "-");
    for part in normalized.split(',').map(|part| part.trim()) {
        if part.is_empty() {
            return None;
        }
        if part.chars().all(|ch| ch.is_ascii_digit()) {
            numbers.push(part.to_string());
            continue;
        }
        let (start, end) = part.split_once('-')?;
        if start.is_empty()
            || end.is_empty()
            || !start.chars().all(|ch| ch.is_ascii_digit())
            || !end.chars().all(|ch| ch.is_ascii_digit())
        {
            return None;
        }
        let start = start.parse::<usize>().ok()?;
        let end = end.parse::<usize>().ok()?;
        if end < start || end - start > 50 {
            return None;
        }
        for number in start..=end {
            numbers.push(number.to_string());
        }
        ranged = true;
    }
    if numbers.is_empty() {
        None
    } else {
        Some((numbers, ranged))
    }
}

fn has_three_digit_bracket(text: &str) -> bool {
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let Some(end) = rest[start..].find(']') else {
            return false;
        };
        let inner = &rest[start + 1..start + end];
        if inner.len() == 3 && inner.chars().all(|ch| ch.is_ascii_digit()) {
            return true;
        }
        rest = &rest[start + end + 1..];
    }
    false
}

fn looks_like_crystal_direction(text: &str, start: usize, end: usize) -> bool {
    let inner = text[start + 1..end - 1].trim();
    if inner.len() != 3 || !inner.chars().all(|ch| ch.is_ascii_digit()) {
        return false;
    }
    let before: String = text[..start]
        .chars()
        .rev()
        .take(80)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let after: String = text[end..].chars().take(40).collect();
    let nearby = format!("{} {}", before.to_lowercase(), after.to_lowercase());
    if has_three_digit_bracket(&nearby) {
        return true;
    }
    [
        "along",
        "orientation",
        "oriented",
        "direction",
        "plane",
        "surface",
        "crystal",
        "crystallographic",
        "axis",
        "lattice",
    ]
    .iter()
    .any(|keyword| nearby.contains(keyword))
}

fn marker_numbers_resolved(text: &str, targets: &std::collections::HashMap<String, usize>) -> bool {
    let trimmed = text.trim();
    if !trimmed.starts_with('[')
        || !trimmed.ends_with(']')
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_digit() || "[] ,-–—".contains(ch))
    {
        return true;
    }
    let mut saw_number = false;
    let mut digits = String::new();
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if !digits.is_empty() {
            saw_number = true;
            if !targets.contains_key(&digits) {
                return false;
            }
            digits.clear();
        }
    }
    if !digits.is_empty() {
        saw_number = true;
        if !targets.contains_key(&digits) {
            return false;
        }
    }
    saw_number
}

fn render_resolved_bracket_cluster(
    text: &str,
    targets: &std::collections::HashMap<String, usize>,
) -> Option<(String, usize)> {
    let mut rest = text;
    let mut out = String::new();
    let mut count = 0usize;
    while let Some(start) = rest.find('[') {
        out.push_str(&xml_text(&rest[..start]));
        let end = start + rest[start..].find(']')? + 1;
        let marker = &rest[start..end];
        let inner = marker.trim_start_matches('[').trim_end_matches(']');
        let (numbers, ranged) = parse_marker_numbers(inner)?;
        if numbers.iter().any(|number| !targets.contains_key(number)) {
            return None;
        }
        for (index, number) in numbers.iter().enumerate() {
            let display = if ranged || numbers.len() == 1 {
                format!("[{number}]")
            } else if index == 0 {
                format!("[{number},")
            } else if index + 1 == numbers.len() {
                format!("{number}]")
            } else {
                format!("{number},")
            };
            let target = targets.get(number).copied()?;
            out.push_str(&format!(
                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                target,
                xml_text(&display)
            ));
            count += 1;
        }
        rest = &rest[end..];
    }
    out.push_str(&xml_text(rest));
    Some((out, count))
}

fn emit_text_bibr(
    out: &mut String,
    text: &str,
    counter: &mut usize,
    targets: &std::collections::HashMap<String, usize>,
    suppress_leading_bracket: bool,
) {
    let mut rest = text;
    let mut suppress_leading_bracket = suppress_leading_bracket;
    while let Some(start) = rest.find('[') {
        let Some(end_rel) = rest[start..].find(']') else {
            out.push_str(&xml_text(rest));
            return;
        };
        let end = start + end_rel + 1;
        let marker = &rest[start..end];
        if !java_compat() && looks_like_crystal_direction(rest, start, end) {
            out.push_str(&xml_text(marker));
            rest = &rest[end..];
            continue;
        }
        if !java_compat() && !marker_numbers_resolved(marker, targets) {
            out.push_str(&xml_text(marker));
            rest = &rest[end..];
            continue;
        }
        if suppress_leading_bracket && start == 0 {
            suppress_leading_bracket = false;
            let inner = marker.trim_start_matches('[').trim_end_matches(']');
            if !inner.is_empty()
                && inner.chars().all(|ch| ch.is_ascii_digit() || ch == ',' || ch == '-')
            {
                out.push_str(&xml_text(marker));
                rest = &rest[end..];
                continue;
            }
        }
        emit_text_authors(out, &rest[..start], counter, targets);
        // Java's reference marker matcher treats a run such as `[11] [13]` as one
        // marker.  No single bibliography entry matches the whole run, so the
        // resulting `<ref>` stays unresolved.
        let mut combined_end = end;
        let mut groups = 1usize;
        loop {
            let tail = &rest[combined_end..];
            let trimmed = tail.trim_start_matches([' ', '\t', '\n']);
            if trimmed.len() == tail.len() {
                break;
            }
            let Some(close) = trimmed.strip_prefix('[').and_then(|value| value.find(']')) else {
                break;
            };
            let inner = trimmed[1..close + 1].trim();
            if inner.is_empty() || !inner.chars().all(|ch| ch.is_ascii_digit()) {
                break;
            }
            let consumed = tail.len() - trimmed.len() + close + 2;
            combined_end += consumed;
            groups += 1;
        }
        if groups > 1 {
            if !java_compat() {
                if let Some((rendered, count)) =
                    render_resolved_bracket_cluster(&rest[start..combined_end], targets)
                {
                    out.push_str(&rendered);
                    *counter += count;
                } else {
                    out.push_str(&xml_text(&rest[start..combined_end]));
                }
            } else {
                out.push_str(&format!(
                    "<ref type=\"bibr\">{}</ref>",
                    xml_text(&rest[start..combined_end])
                ));
                *counter += 1;
            }
            rest = &rest[combined_end..];
            continue;
        }
        let inner = marker.trim_start_matches('[').trim_end_matches(']');
        let Some((numbers, ranged)) = parse_marker_numbers(inner) else {
            out.push_str(&xml_text(marker));
            rest = &rest[end..];
            continue;
        };
        if numbers.iter().any(|number| !targets.contains_key(number)) {
            // Text fallback: Java only wraps a callout when every number has a
            // bibliography entry; otherwise the original text stays untouched.
            out.push_str(&xml_text(marker));
            rest = &rest[end..];
            continue;
        }
        for (index, number) in numbers.iter().enumerate() {
            let display = if ranged || numbers.len() == 1 {
                format!("[{number}]")
            } else if index == 0 {
                format!("[{number},")
            } else if index + 1 == numbers.len() {
                format!("{number}]")
            } else {
                format!("{number},")
            };
            let target = targets.get(number).copied().unwrap_or(0);
            out.push_str(&format!(
                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                target,
                xml_text(&display)
            ));
            *counter += 1;
        }
        rest = &rest[end..];
    }
    emit_text_authors(out, rest, counter, targets);
}

fn push_unresolved_bibr(out: &mut String, text: &str, counter: &mut usize, html: bool) {
    let escaped = if html {
        html_encode(text)
    } else {
        xml_text(text)
    };
    if java_compat() {
        out.push_str(&format!("<ref type=\"bibr\">{escaped}</ref>"));
        *counter += 1;
    } else {
        out.push_str(&escaped);
    }
}

fn emit_text_authors(
    out: &mut String,
    text: &str,
    counter: &mut usize,
    targets: &std::collections::HashMap<String, usize>,
) {
    let mut rest = text;
    while let Some((start, end, target)) = find_author_span(rest, targets) {
        let mut start = start;
        if start > 0 && rest.as_bytes()[start - 1] == b'(' {
            start -= 1;
        }
        let mut prefix = &rest[..start];
        if prefix.ends_with(" (") && start > 0 {
            prefix = &rest[..start - 1];
        }
        out.push_str(&xml_text(prefix));
        out.push_str(&format!(
            "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
            target,
            html_encode(&rest[start..end])
        ));
        *counter += 1;
        rest = &rest[end..];
    }
    out.push_str(&xml_text(rest));
}

fn find_author_span(
    text: &str,
    targets: &std::collections::HashMap<String, usize>,
) -> Option<(usize, usize, usize)> {
    let lower = text.to_ascii_lowercase();
    let mut best: Option<(usize, usize, usize)> = None;
    for (key, value) in targets {
        if *value == usize::MAX {
            continue;
        }
        let Some(spec) = key.strip_prefix("author:") else {
            continue;
        };
        let Some((surname, year)) = spec.split_once('|') else {
            continue;
        };
        let word = surname.split_whitespace().last().unwrap_or(surname);
        if word.len() < 3 {
            continue;
        }
        let mut search = 0usize;
        while search < lower.len() {
            let Some(relative_start) = lower[search..].find(word) else {
                break;
            };
            let start = search + relative_start;
            let search_from = start + word.len();
            let mut window_end = (search_from + 32).min(lower.len());
            while window_end > search_from && !lower.is_char_boundary(window_end) {
                window_end -= 1;
            }
            if let Some(relative) = lower[search_from..window_end].find(year) {
                let mut end = search_from + relative + year.len();
                let preceded_by_paren = start > 0 && text.as_bytes()[start - 1] == b'(';
                if !preceded_by_paren && text[end..].starts_with(')') {
                    end += 1;
                }
                if best.map(|(best_start, _, _)| start < best_start).unwrap_or(true) {
                    best = Some((start, end, *value));
                }
                break;
            }
            search = start + word.len();
        }
    }
    best
}

fn split_and_year_pair(text: &str) -> Option<(&str, &str)> {
    if !text.contains(" and ") || count_years(text) < 2 {
        return None;
    }
    let position = text.rfind(" and ")?;
    let left = &text[..position + 4];
    let right = &text[position + 5..];
    if left.trim().is_empty() || right.trim().is_empty() {
        return None;
    }
    Some((left, right))
}

fn count_years(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut count = 0usize;
    let mut index = 0usize;
    while index + 4 <= bytes.len() {
        let candidate = &text[index..index + 4];
        let before_ok = index == 0 || !bytes[index - 1].is_ascii_digit();
        let after_ok = index + 4 == bytes.len() || !bytes[index + 4].is_ascii_digit();
        if before_ok
            && after_ok
            && (candidate.starts_with("19") || candidate.starts_with("20"))
            && candidate.bytes().all(|byte| byte.is_ascii_digit())
        {
            count += 1;
            index += 4;
        } else {
            index += 1;
        }
    }
    count
}

fn year_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut years: Vec<String> = Vec::new();
    let mut index = 0usize;
    while index + 4 <= chars.len() {
        let candidate: String = chars[index..index + 4].iter().collect();
        let before_ok = index == 0 || !chars[index - 1].is_ascii_digit();
        let after_ok = index + 4 == chars.len() || !chars[index + 4].is_ascii_digit();
        if before_ok
            && after_ok
            && (candidate.starts_with("19") || candidate.starts_with("20"))
            && candidate.chars().all(|ch| ch.is_ascii_digit())
        {
            // `2007a` / `2007b` are distinct bibliography keys; folding them
            // into `2007` makes two different papers share a target.
            let suffix = chars
                .get(index + 4)
                .filter(|ch| ch.is_ascii_alphabetic())
                .map(|ch| ch.to_ascii_lowercase());
            let mut token = candidate;
            if let Some(suffix) = suffix {
                token.push(suffix);
                index += 5;
            } else {
                index += 4;
            }
            years.push(token);
        } else {
            index += 1;
        }
    }
    years
}

fn find_author_target(
    text: &str,
    targets: &std::collections::HashMap<String, usize>,
) -> Option<usize> {
    let lower = text.to_lowercase();
    let years = year_tokens(&lower);
    if years.len() != 1 {
        return None;
    }
    let year = &years[0];
    // Java's author-year matcher only knows a bare four-digit year. A suffixed
    // marker (`2007a`) is ambiguous there, so the oracle leaves it unresolved;
    // the corrected profile keeps the suffix and resolves the right entry.
    if java_compat() && year.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    let stop_words = [
        "the", "this", "that", "these", "those", "see", "figure", "fig", "table", "equation",
        "section", "in", "we", "however", "for", "on", "and", "of", "a", "an", "by", "with",
        "from", "as", "at", "et", "al",
    ];
    let mut found: Option<usize> = None;
    let mut candidates = 0usize;
    for word in text.split(|ch: char| !ch.is_alphanumeric() && ch != '-') {
        if word.chars().count() < 2 {
            continue;
        }
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        if !first.is_uppercase() {
            continue;
        }
        let lower_word = word.to_lowercase();
        if stop_words.contains(&lower_word.as_str()) {
            continue;
        }
        let key = format!("author:{lower_word}|{year}");
        let Some(target) = targets.get(&key).copied() else {
            continue;
        };
        if target == usize::MAX {
            continue;
        }
        candidates += 1;
        match found {
            Some(existing) if existing != target => return None,
            Some(_) => {}
            None => found = Some(target),
        }
    }
    if candidates > 0 {
        found
    } else {
        None
    }
}

fn relaxed_figure_target(
    prefix: &str,
    raw: &str,
    targets: &std::collections::HashMap<String, usize>,
) -> Option<usize> {
    if !java_compat() {
        return None;
    }
    let needle = raw.to_lowercase();
    let mut best: Option<usize> = None;
    let key_prefix = format!("{prefix}:");
    for (key, target) in targets {
        let Some(label) = key.strip_prefix(&key_prefix) else {
            continue;
        };
        if label.is_empty() {
            continue;
        }
        if needle.contains(&label.to_lowercase())
            && best.map_or(true, |current| *target > current)
        {
            best = Some(*target);
        }
    }
    best
}

fn emit_bibr(
    out: &mut String,
    text: &str,
    counter: &mut usize,
    targets: &std::collections::HashMap<String, usize>,
    keep_unsolved_callout: bool,
) {
    let trimmed = text.trim();
    if !java_compat() && targets.is_empty() {
        out.push_str(&xml_text(text));
        return;
    }
    if !java_compat() && !marker_numbers_resolved(trimmed, targets) {
        out.push_str(&xml_text(text));
        return;
    }
    if java_compat()
        && trimmed.starts_with('[')
        && trimmed.ends_with(']')
        && trimmed.contains(", ")
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() > 1
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
        {
            let first_display = format!("[{},", parts[0]);
            match targets.get(parts[0]) {
                Some(target) => out.push_str(&format!(
                    "<ref type=\"bibr\" target=\"#b{target}\">{}</ref>",
                    xml_text(&first_display)
                )),
                None => out.push_str(&format!(
                    "<ref type=\"bibr\">{}</ref>",
                    xml_text(&first_display)
                )),
            }
            *counter += 1;
            for (index, number) in parts.iter().enumerate().skip(1) {
                let display = if index + 1 == parts.len() {
                    format!("{number}]")
                } else {
                    format!("{number},")
                };
                match targets.get(*number) {
                    Some(target) => out.push_str(&format!(
                        "<ref type=\"bibr\" target=\"#b{target}\">{}</ref>",
                        xml_text(&display)
                    )),
                    None => out.push_str(&format!(
                        "<ref type=\"bibr\">{}</ref>",
                        xml_text(&display)
                    )),
                }
                *counter += 1;
            }
            return;
        }
    }
    // `[11] [13]`: several adjacent markers form one unsolved marker in Java.
    let mut cursor = 0usize;
    let mut groups = 0usize;
    let bytes = trimmed.as_bytes();
    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'[' {
            break;
        }
        let Some(close) = trimmed[cursor + 1..].find(']') else {
            break;
        };
        let inner = &trimmed[cursor + 1..cursor + 1 + close];
        if inner.is_empty() || !inner.bytes().all(|byte| byte.is_ascii_digit()) {
            break;
        }
        cursor += close + 2;
        groups += 1;
    }
    if groups > 1 && cursor == bytes.len() {
        if !java_compat() {
            if let Some((rendered, count)) = render_resolved_bracket_cluster(trimmed, targets) {
                out.push_str(&rendered);
                *counter += count;
            } else {
                out.push_str(&xml_text(trimmed));
            }
        } else {
            out.push_str(&format!(
                "<ref type=\"bibr\">{}</ref>",
                xml_text(trimmed)
            ));
            *counter += 1;
        }
        return;
    }
    let mut rest = trimmed;
    if trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.contains(';') {
        let mut start = 0usize;
        for (index, ch) in trimmed.char_indices() {
            if ch == ';' {
                let end = index + ch.len_utf8();
                let segment = &trimmed[start..end];
                if let Some(target) = find_author_target(segment, targets) {
                    out.push_str(&format!(
                        "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                        target,
                        html_encode(segment)
                    ));
                    *counter += 1;
                } else {
                    push_unresolved_bibr(out, segment, counter, true);
                }
                start = end;
            }
        }
        let segment = &trimmed[start..];
        if !segment.is_empty() {
            if let Some(target) = find_author_target(segment, targets) {
                out.push_str(&format!(
                    "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                    target,
                    html_encode(segment)
                ));
                *counter += 1;
            } else {
                push_unresolved_bibr(out, segment, counter, true);
            }
        }
        return;
    }
    if trimmed.starts_with('(') && trimmed.ends_with(')') {
        let inner = &trimmed[1..trimmed.len() - 1];
        if let Some((numbers, _)) = parse_marker_numbers(inner) {
            for number in &numbers {
                match targets
                    .get(&format!("paren:{number}"))
                    .or_else(|| targets.get(number))
                    .copied()
                {
                    Some(target) => out.push_str(&format!(
                        "<ref type=\"bibr\" target=\"#b{}\">({number})</ref>",
                        target
                    )),
                    None => {
                        out.push('(');
                        out.push_str(number);
                        out.push(')');
                    }
                }
                *counter += 1;
            }
            return;
        }
    }
    while let Some(start) = rest.find('[') {
        if let Some(end_rel) = rest[start..].find(']') {
            let end = start + end_rel + 1;
            let before = &rest[..start];
            if !before.trim().is_empty() {
                out.push_str(&xml_text(before));
            }
            let marker = &rest[start..end];
            if !out.ends_with(' ') {
                out.push(' ');
            }
            let inner = marker.trim_start_matches('[').trim_end_matches(']');
            if let Some((numbers, ranged)) = parse_marker_numbers(inner) {
                if numbers.iter().any(|number| !targets.contains_key(number)) {
                    if numbers.len() > 1 {
                        if !java_compat() && !ranged && inner.contains(',') {
                            let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
                            if parts.len() > 1
                                && parts.iter().all(|part| {
                                    !part.is_empty()
                                        && part.chars().all(|ch| ch.is_ascii_digit())
                                })
                            {
                                for (index, number) in parts.iter().enumerate() {
                                    let display = if index == 0 {
                                        format!("[{number},")
                                    } else if index + 1 == parts.len() {
                                        format!("{number}]")
                                    } else {
                                        format!("{number},")
                                    };
                                    match targets.get(*number) {
                                        Some(target) => {
                                            out.push_str(&format!(
                                                "<ref type=\"bibr\" target=\"#b{target}\">{}</ref>",
                                                xml_text(&display)
                                            ));
                                            *counter += 1;
                                        }
                                        None => push_unresolved_bibr(
                                            out, &display, counter, false,
                                        ),
                                    }
                                }
                                rest = &rest[end..];
                                continue;
                            }
                        }
                        out.push_str(&xml_text(marker));
                    } else {
                        push_unresolved_bibr(out, marker, counter, false);
                    }
                    rest = &rest[end..];
                    continue;
                }
                for (index, number) in numbers.iter().enumerate() {
                    let display = if ranged || numbers.len() == 1 {
                        format!("[{number}]")
                    } else if index == 0 {
                        format!("[{number},")
                    } else if index + 1 == numbers.len() {
                        format!("{number}]")
                    } else {
                        format!("{number},")
                    };
                    let target = targets.get(number).copied().unwrap_or(0);
                    out.push_str(&format!(
                        "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                        target,
                        xml_text(&display)
                    ));
                    *counter += 1;
                }
                rest = &rest[end..];
                continue;
            }
            let target = numeric_marker(marker)
                .and_then(|number| targets.get(&number).copied());
            match target {
                Some(target) => out.push_str(&format!(
                    "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                    target,
                    xml_text(marker)
                )),
                None => {
                    if java_compat() {
                        out.push_str(&xml_text(marker));
                        *counter += 1;
                    } else {
                        push_unresolved_bibr(out, marker, counter, false);
                    }
                }
            }
            rest = &rest[end..];
        } else {
            break;
        }
    }
    if !trimmed.is_empty() && trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        if let Some(target) = targets.get(trimmed).copied() {
            out.push_str(&format!(
                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                target,
                xml_text(trimmed)
            ));
            *counter += 1;
        } else {
            push_unresolved_bibr(out, trimmed, counter, false);
        }
        return;
    }
    if !rest.trim().is_empty() {
        let trimmed_rest = rest.trim();
        if let Some((left, right)) = split_and_year_pair(trimmed_rest) {
            for part in [left, right] {
                let display = part.trim_end();
                match find_author_target(display, targets) {
                    Some(target) => {
                        out.push_str(&format!(
                            "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                            target,
                            html_encode(display)
                        ));
                        *counter += 1;
                    }
                    None => push_unresolved_bibr(out, display, counter, true),
                }
            }
        } else if let Some(target) = find_author_target(trimmed_rest, targets) {
            out.push_str(&format!(
                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                target,
                html_encode(trimmed_rest)
            ));
            *counter += 1;
        } else if java_compat()
            && keep_unsolved_callout
            && year_tokens(trimmed_rest)
                .iter()
                .any(|year| year.chars().any(|ch| ch.is_ascii_alphabetic()))
        {
            // The oracle cannot resolve `2007a`; it still keeps the whole
            // marker (even when a semicolon split it) unresolved.
            out.push_str(&format!(
                "<ref type=\"bibr\">{}</ref>",
                html_encode(trimmed_rest)
            ));
            *counter += 1;
        } else if let Some((start, end, target)) =
            find_author_span(trimmed_rest, targets)
        {
            if start > 0 {
                out.push_str(&xml_text(&trimmed_rest[..start]));
            }
            out.push_str(&format!(
                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                target,
                html_encode(&trimmed_rest[start..end])
            ));
            if end < trimmed_rest.len() {
                out.push_str(&xml_text(&trimmed_rest[end..]));
            }
            *counter += 1;
        } else if java_compat()
            && keep_unsolved_callout
            && trimmed_rest.starts_with(|ch: char| ch.is_ascii_digit())
            && trimmed_rest.contains(" (")
            && trimmed_rest.ends_with(')')
        {
            // Unresolved page-range/year callout such as `379-385 (1987)`.
            out.push_str(&format!(
                "<ref type=\"bibr\">{}</ref>",
                xml_text(trimmed_rest)
            ));
            *counter += 1;
        } else if java_compat()
            && keep_unsolved_callout
            && (trimmed_rest.starts_with('(') || trimmed_rest.starts_with('['))
        {
            out.push_str(&format!(
                "<ref type=\"bibr\">{}</ref>",
                xml_text(trimmed_rest)
            ));
            *counter += 1;
        } else {
            out.push_str(&xml_text(rest));
        }
    }
}

fn write_section(
    out: &mut String,
    section: &crate::bodyassembly::Section,
    top: bool,
    ref_counter: &mut usize,
    targets: &std::collections::HashMap<String, usize>,
    figure_count: usize,
    keep_unsolved_callout: bool,
) {
    if top {
        out.push_str("<div xmlns=\"http://www.tei-c.org/ns/1.0\">");
    } else {
        out.push_str("<div>");
    }
    if section.level > 0 {
        out.push_str("<head");
        if !section.number.is_empty() {
            out.push_str(&format!(" n=\"{}\"", xml_text(&section.number)));
        }
        out.push('>');
        out.push_str(&xml_text(&section.head));
        out.push_str("</head>");
    }
    let mut equation_at = 0usize;
    for (paragraph_index, paragraph) in section.paragraphs.iter().enumerate() {
        while equation_at < section.equations.len()
            && section.equations[equation_at].0 <= paragraph_index
        {
            if let Some(formula) = section.equations[equation_at].1.to_tei() {
                out.push_str(&formula);
            }
            equation_at += 1;
        }
        out.push_str("<p>");
        if std::env::var_os("GROBID_TRACE_INLINE").is_some()
            && paragraph.text().contains("Hu W")
        {
            eprintln!("HU INLINES {:?}", paragraph.inlines);
        }
        if std::env::var_os("GROBID_TRACE_INLINE").is_some()
            && paragraph
                .inlines
                .iter()
                .any(|inline| format!("{inline:?}").contains("Market-Driven Requirement Engineering"))
        {
            for inline in &paragraph.inlines {
                eprintln!("INL {inline:?}");
            }
        }
        let mut index = 0usize;
        while index < paragraph.inlines.len() {
            let inline = &paragraph.inlines[index];
            if let crate::bodyassembly::Inline::Bibr { text, superscript } = inline {
                // Adjacent citation markers are a single unsolved marker in
                // Java, e.g. `[11] [13]` becomes one `<ref>` without a target.
                let mut combined = text.trim().to_string();
                let mut groups = 1usize;
                let mut cursor = index + 1;
                loop {
                    let Some(crate::bodyassembly::Inline::Text(space)) =
                        paragraph.inlines.get(cursor)
                    else {
                        break;
                    };
                    if !space.chars().all(|ch| ch.is_whitespace()) {
                        break;
                    }
                    let Some(crate::bodyassembly::Inline::Bibr {
                        text: next,
                        superscript: next_superscript,
                    }) = paragraph.inlines.get(cursor + 1)
                    else {
                        break;
                    };
                    if next_superscript != superscript {
                        break;
                    }
                    combined.push_str(space);
                    combined.push_str(next.trim());
                    groups += 1;
                    cursor += 2;
                }
                if groups > 1 {
                    if !out.ends_with(' ') && !out.ends_with("<p>") {
                        out.push(' ');
                    }
                    if java_compat() {
                        out.push_str(&format!(
                            "<ref type=\"bibr\">{}</ref>",
                            xml_text(&combined)
                        ));
                    } else if let Some((rendered, count)) =
                        render_resolved_bracket_cluster(&combined, targets)
                    {
                        out.push_str(&rendered);
                        *ref_counter += count;
                    } else {
                        out.push_str(&xml_text(&combined));
                    }
                    if text.ends_with(|ch: char| ch.is_whitespace()) && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    index = cursor;
                    continue;
                }
            }
            match inline {
                crate::bodyassembly::Inline::Text(text) => {
                    if out.ends_with("</ref>")
                        && text
                            .chars()
                            .next()
                            .map(|c| c.is_alphanumeric())
                            .unwrap_or(false)
                    {
                        out.push(' ');
                    }
                    let previous_bibr = {
                        let mut cursor = index;
                        let mut found = false;
                        while cursor > 0 {
                            cursor -= 1;
                            match &paragraph.inlines[cursor] {
                                crate::bodyassembly::Inline::Text(value)
                                    if value.chars().all(|ch| ch.is_whitespace()) => {}
                                crate::bodyassembly::Inline::Bibr { .. } => {
                                    found = true;
                                    break;
                                }
                                _ => break,
                            }
                        }
                        found
                    };
                    emit_text_bibr(out, text, ref_counter, targets, java_compat() && previous_bibr);
                }
                crate::bodyassembly::Inline::Bibr { text, superscript } => {
                    if std::env::var_os("GROBID_TRACE_BIBR").is_some() {
                        eprintln!("BIBR {text:?} superscript={superscript} policy={:?}", superscript_policy());
                    }
                    let previous_bibr = {
                        let mut cursor = index;
                        let mut found = false;
                        while cursor > 0 {
                            cursor -= 1;
                            match &paragraph.inlines[cursor] {
                                crate::bodyassembly::Inline::Text(value)
                                    if value.chars().all(|ch| ch.is_whitespace()) => {}
                                crate::bodyassembly::Inline::Bibr { .. } => {
                                    found = true;
                                    break;
                                }
                                _ => break,
                            }
                        }
                        found
                    };
                    if !java_compat()
                        && !text.trim().is_empty()
                        && text.trim().chars().all(|ch| ch.is_ascii_digit())
                        && (!*superscript
                            || out.trim_end().ends_with(['∑', '=', '/', '+', '−', '×']))
                    {
                        out.push_str(&xml_text(text));
                        index += 1;
                        continue;
                    }
                    if java_compat()
                        && previous_bibr
                        && text.trim().starts_with('[')
                        && text.trim().ends_with(']')
                    {
                        out.push_str(&xml_text(text.trim()));
                        *ref_counter += 1;
                        index += 1;
                        continue;
                    }
                    // Java always prefixes a marker cluster with a space and
                    // keeps the cluster's trailing space.
                    if !out.ends_with(' ') && !out.ends_with("<p>") {
                        out.push(' ');
                    }
                    let accepted = superscript_policy()
                        .map(|policy| policy == *superscript)
                        .unwrap_or(true);
                    if accepted {
                        emit_bibr(
                            out,
                            text,
                            ref_counter,
                            targets,
                            keep_unsolved_callout,
                        );
                    } else {
                        out.push_str(&xml_text(text.trim()));
                    }
                    if text.ends_with(|ch: char| ch.is_whitespace()) && !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                crate::bodyassembly::Inline::Superscript(text) => {
                    let accepted = superscript_policy() != Some(false);
                    let math_context =
                        out.trim_end().ends_with(['∑', '=', '/', '+', '−', '×', '^']);
                    if accepted && !(!java_compat() && math_context) {
                        if let Some(target) = targets.get(text.trim()).copied() {
                            out.push_str(&format!(
                                "<ref type=\"bibr\" target=\"#b{}\">{}</ref>",
                                target,
                                xml_text(text)
                            ));
                        } else {
                            out.push_str(&xml_text(text));
                        }
                    } else {
                        out.push_str(&xml_text(text));
                    }
                }
                crate::bodyassembly::Inline::Figure(text) => {
                    if !out.ends_with(' ') {
                        out.push(' ');
                    }
                    let mut parts: Vec<String> = Vec::new();
                    static FIGURE_SEPARATOR: std::sync::OnceLock<regex::Regex> =
                        std::sync::OnceLock::new();
                    let separator = FIGURE_SEPARATOR
                        .get_or_init(|| regex::Regex::new(r"(and|&|,)").unwrap());
                    let mut last = 0usize;
                    for found in separator.find_iter(text) {
                        if found.start() > last {
                            parts.push(text[last..found.start()].to_string());
                        }
                        parts.push(found.as_str().to_string());
                        last = found.end();
                    }
                    if last < text.len() {
                        parts.push(text[last..].to_string());
                    }
                    for part in parts {
                        let raw = part.trim();
                        if raw.is_empty() {
                            continue;
                        }
                        if raw == "and" || raw == "&" || raw == "," {
                            out.push_str(raw);
                            continue;
                        }
                        let number = numeric_marker(raw);
                        let target = number
                            .as_deref()
                            .and_then(|value| targets.get(&format!("figure:{value}")).copied())
                            .or_else(|| relaxed_figure_target("figure", raw, targets));
                        if let Some(target) = target {
                            out.push_str(&format!(
                                "<ref type=\"figure\" target=\"#fig_{}\">{}</ref>",
                                target,
                                html_encode(raw)
                            ));
                        } else {
                            out.push_str(&format!(
                                "<ref type=\"figure\">{}</ref>",
                                html_encode(raw)
                            ));
                        }
                    }
                    let _ = figure_count;
                }
                crate::bodyassembly::Inline::Table(text) => {
                    if text.contains(" and ") {
                        if !out.ends_with(' ')
                            && out
                                .chars()
                                .last()
                                .map(|ch| ch.is_alphanumeric())
                                .unwrap_or(false)
                        {
                            out.push(' ');
                        }
                        out.push_str(&xml_text(text));
                    } else {
                        if !out.ends_with(' ') {
                            out.push(' ');
                        }
                        let target = numeric_marker(text)
                            .as_deref()
                            .and_then(|value| targets.get(&format!("table:{value}")).copied());
                        if let Some(target) = target {
                            out.push_str(&format!(
                                "<ref type=\"table\" target=\"#tab_{}\">{}</ref>",
                                target,
                                html_encode(text)
                            ));
                        } else {
                            out.push_str(&format!(
                                "<ref type=\"table\">{}</ref>",
                                html_encode(text)
                            ));
                        }
                    }
                }
                crate::bodyassembly::Inline::Equation(text) => {
                    if !out.ends_with(' ') {
                        out.push(' ');
                    }
                    let key = format!("formula:{}", text.trim().trim_matches(|ch: char| {
                        ch.is_whitespace() || "()[]{}.,:;".contains(ch)
                    }));
                    if let Some(target) = targets.get(&key) {
                        out.push_str(&format!(
                            "<ref type=\"formula\" target=\"#formula_{}\">{}</ref>",
                            target,
                            html_encode(text)
                        ));
                    } else {
                        out.push_str(&format!(
                            "<ref type=\"formula\">{}</ref>",
                            html_encode(text)
                        ));
                    }
                }
                crate::bodyassembly::Inline::Footnote(identifier) => {
                    out.push_str(&format!(
                        "<ref type=\"foot\" target=\"#{}\">{}</ref>",
                        xml_text(identifier),
                        xml_text(identifier)
                    ));
                }
            }
            index += 1;
        }
        out.push_str("</p>");
    }
    while equation_at < section.equations.len() {
        if let Some(formula) = section.equations[equation_at].1.to_tei() {
            out.push_str(&formula);
        }
        equation_at += 1;
    }
    for child in &section.children {
        write_section(
            out,
            child,
            false,
            ref_counter,
            targets,
            figure_count,
            keep_unsolved_callout,
        );
    }
    out.push_str("</div>");
}

/// `BiblioItem.toTEI` editor block: parsed persons when available, otherwise
/// the raw editor string split on `;`.
fn write_editors(out: &mut String, item: &BiblioItem) {
    if let Some(editors) = item.full_editors.as_deref().filter(|value| !value.is_empty()) {
        let malformed = editors.iter().any(|editor| {
            let names = [
                editor.first_name.as_deref(),
                editor.middle_name.as_deref(),
                editor.last_name.as_deref(),
            ];
            names.iter().flatten().any(|name| {
                name.chars().any(|ch| ch.is_ascii_digit())
                    || name.trim_matches(|ch: char| !ch.is_alphanumeric()).is_empty()
            }) || names.iter().all(|name| name.is_none())
        });
        let spaced_initials = item.editors.as_deref().is_some_and(|raw| {
            let parts: Vec<&str> = raw.split_whitespace().collect();
            parts.len() == 3
                && parts[..2].iter().all(|part| {
                    part.len() == 2
                        && part.ends_with('.')
                        && part.chars().next().is_some_and(|ch| ch.is_ascii_uppercase())
                })
                && parts[2].chars().all(|ch| ch.is_alphabetic())
        });
        if java_compat() && spaced_initials {
            if let Some(raw) = item.editors.as_deref().filter(|raw| !raw.trim().is_empty()) {
                out.push_str(&format!(
                    "\t\t\t\t\t<editor>{}</editor>\n",
                    html_encode(raw.trim())
                ));
                return;
            }
        }
        if malformed {
            if let Some(raw) = item.editors.as_deref().filter(|raw| !raw.trim().is_empty()) {
                out.push_str(&format!(
                    "\t\t\t\t\t<editor>{}</editor>\n",
                    html_encode(raw.trim())
                ));
                return;
            }
        }
        for editor in editors {
            let Some(person) = person_xml(editor) else {
                continue;
            };
            // A single hyphenated surname is often parsed as a forename. Java's
            // editor rendering keeps the raw token as `<surname>`.
            let single_raw = if editors.len() == 1 {
                item.editors.as_deref().and_then(|raw| {
                    let mut cleaned = raw.trim().to_string();
                    for suffix in [" et al.", " et al", ", et al.", ", et al"] {
                        if let Some(stripped) = cleaned.strip_suffix(suffix) {
                            cleaned = stripped.trim().to_string();
                        }
                    }
                    cleaned = cleaned.replace("- ", "-");
                    (!cleaned.is_empty() && !cleaned.contains([' ', ',', ';']))
                        .then_some(cleaned)
                })
            } else {
                None
            };
            out.push_str("\t\t\t\t\t<editor>\n");
            if let Some(raw) = single_raw {
                out.push_str("\t\t\t\t\t\t<persName><surname>");
                out.push_str(&xml_text(&raw));
                out.push_str("</surname></persName>\n");
            } else {
                out.push_str("\t\t\t\t\t\t");
                out.push_str(&person.replace(" xmlns=\"http://www.tei-c.org/ns/1.0\"", ""));
                out.push('\n');
            }
            out.push_str("\t\t\t\t\t</editor>\n");
        }
    } else if let Some(editors) = item.editors.as_deref().filter(|value| !value.trim().is_empty()) {
        for editor in editors.split(';') {
            out.push_str(&format!(
                "\t\t\t\t\t<editor>{}</editor>\n",
                html_encode(editor.trim())
            ));
        }
    }
}

fn write_reference(out: &mut String, item: &BiblioItem, index: usize) {
    // `BiblioItem.toTEI(int, int, GrobidAnalysisConfig)` for the fields the
    // 0.9.1 citation parser fills in.
    out.push_str(&format!(
        "\t\t\t<biblStruct status=\"extracted\" xml:id=\"b{index}\">\n"
    ));
    let has_analytic = !((item.book_title.is_none()
        && item.journal.is_none()
        && item.serie_title.is_none())
        || (item.book_title.is_some()
            && item.title.is_none()
            && item.journal.is_none()
            && item.serie_title.is_none()));
    if has_analytic {
        out.push_str("\t\t\t\t<analytic>\n");
    } else {
        out.push_str("\t\t\t\t<monogr>\n");
    }
    if has_analytic {
        if let Some(title) = item.title.as_deref() {
            out.push_str(&format!(
                "\t\t\t\t\t<title level=\"a\" type=\"main\">{}</title>\n",
                html_encode(&dehyphenize_line_break(title))
            ));
        } else if item.book_title.is_none() {
            out.push_str("\t\t\t\t\t<title/>\n");
        }
    } else if let Some(title) = item.title.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<title level=\"m\" type=\"main\">{}</title>\n",
            html_encode(&dehyphenize_line_break(title))
        ));
    } else if item.book_title.is_none() {
        out.push_str("\t\t\t\t\t<title/>\n");
    }
    for author in item.full_authors.as_deref().unwrap_or(&[]) {
        let person = person_xml(author);
        if !java_compat() && person.is_none() {
            continue;
        }
        out.push_str("\t\t\t\t\t<author>");
        if let Some(person) = person {
            out.push_str(&person);
        }
        out.push_str("</author>\n");
    }
    if let Some(collaboration) = item
        .collaboration
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        out.push_str(&format!(
            "\t\t\t\t\t<author><orgName type=\"collaboration\">{}</orgName></author>\n",
            html_encode(collaboration)
        ));
    }
    if let Some(web) = item.web.as_deref().filter(|value| !value.trim().is_empty()) {
        out.push_str(&format!(
            "\t\t\t\t\t<ptr target=\"{}\" />\n",
            html_encode(&grobid_core::unicode::normalize_space(web).replace(' ', ""))
        ));
    }
    if let Some(doi) = item.doi.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "\t\t\t\t\t<idno type=\"DOI\">{}</idno>\n",
            html_encode(doi)
        ));
    }
    if let Some(arxiv) = item.arxiv_id.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "\t\t\t\t\t<idno type=\"arXiv\">{}</idno>\n",
            html_encode(arxiv)
        ));
    }
    if let Some(pubnum) = item.pubnum.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "\t\t\t\t\t<idno>{}</idno>\n",
            html_encode(&grobid_core::unicode::normalize_space(pubnum))
        ));
    }
    if has_analytic {
        out.push_str("\t\t\t\t</analytic>\n\t\t\t\t<monogr>\n");
    }
    if let Some(book) = item.book_title.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<title level=\"m\">{}</title>\n",
            html_encode(&book.replace("- ", "-"))
        ));
    } else if let Some(journal) = item.journal.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<title level=\"j\">{}</title>\n",
            html_encode(journal)
        ));
        if let Some(abbrev) = item.journal_abbrev.as_deref().filter(|s| !s.is_empty()) {
            out.push_str(&format!(
                "\t\t\t\t\t<title level=\"j\" type=\"abbrev\">{}</title>\n",
                html_encode(abbrev)
            ));
        }
    } else if let Some(series) = item.serie_title.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<title level=\"s\">{}</title>\n",
            html_encode(series)
        ));
    }
    write_editors(out, item);
    if item.book_title.is_some() {
        let mut meet_loc = false;
        if let Some(event) = item.event.as_deref().filter(|value| !value.is_empty()) {
            out.push_str("\t\t\t\t\t<meeting>");
            out.push_str(&html_encode(event));
            if item.location.is_some() || item.town.is_some() || item.country.is_some() {
                out.push_str("<address>");
                if let Some(town) = item.town.as_deref() {
                    out.push_str(&format!("<settlement>{}</settlement>", html_encode(town)));
                }
                if let Some(country) = item.country.as_deref() {
                    out.push_str(&country_xml(country));
                }
                if let Some(location) = item.location.as_deref() {
                    if item.town.is_none() && item.country.is_none() {
                        out.push_str(&format!("<addrLine>{}</addrLine>", html_encode(location)));
                    }
                }
                out.push_str("</address>");
                meet_loc = true;
            }
            out.push_str("</meeting>\n");
        } else if let Some(book_title) = item.book_title.as_deref() {
            let mut meeting = book_title.trim().to_string();
            for prefix in [
                "Proceedings of",
                "proceedings of",
                "In Proceedings of the",
                "In: Proceeding of",
                "In Proceedings, ",
                "In Proceedings of",
                "In Proceeding of",
                "in Proceeding of",
                "in Proceeding",
                "In Proceeding",
                "Proceedings",
                "proceedings",
                "In Proc",
                "in Proc",
                "In Proc.",
                "in Proc.",
                "In proc.",
                "in proc",
                "in proc.",
                "In proc",
                "Proc",
                "proc",
                "Proc.",
                "proc.",
                "Acte de la",
                "Acte de",
                "Acte",
                "acte de la",
                "acte de",
                "acte",
            ] {
                if meeting.starts_with(prefix) {
                    meeting = meeting.replace(prefix, "").trim().to_string();
                    meeting = grobid_core::unicode::clean_field(&meeting, false)
                        .unwrap_or(meeting);
                    out.push_str("\t\t\t\t\t<meeting>");
                    out.push_str(&html_encode(&meeting));
                    if item.location.is_some() || item.town.is_some() || item.country.is_some() {
                        out.push_str("<address>");
                        if let Some(town) = item.town.as_deref() {
                            out.push_str(&format!(
                                "<settlement>{}</settlement>",
                                html_encode(town)
                            ));
                        }
                        if let Some(country) = item.country.as_deref() {
                            out.push_str(&country_xml(country));
                        }
                        if let Some(location) = item.location.as_deref() {
                            if item.town.is_none() && item.country.is_none() {
                                out.push_str(&format!(
                                    "<addrLine>{}</addrLine>",
                                    html_encode(location)
                                ));
                            }
                        }
                        out.push_str("</address>");
                        meet_loc = true;
                    }
                    out.push_str("</meeting>\n");
                    break;
                }
            }
        }
        if !meet_loc && (item.location.is_some() || item.town.is_some() || item.country.is_some())
        {
            out.push_str("\t\t\t\t\t<meeting><address>");
            if let Some(town) = item.town.as_deref() {
                out.push_str(&format!("<settlement>{town}</settlement>"));
            }
            if let Some(country) = item.country.as_deref() {
                out.push_str(&country_xml(country));
            }
            if let Some(location) = item.location.as_deref() {
                if item.town.is_none() && item.country.is_none() {
                    out.push_str(&format!("<addrLine>{}</addrLine>", html_encode(location)));
                }
            }
            out.push_str("</address></meeting>\n");
        }
    }
    let has_imprint = item.publication_date.is_some()
        || item.normalized_publication_date.is_some()
        || item.page_range.is_some()
        || item.publisher.is_some()
        || item.volume_block.is_some()
        || item.issue.is_some();
    if has_imprint {
        out.push_str("\t\t\t\t\t<imprint>\n");
        let mut publisher_xml = String::new();
        if let Some(publisher) = item.publisher.as_deref() {
            publisher_xml = format!(
                "\t\t\t\t\t\t<publisher>{}</publisher>\n",
                html_encode(&publisher.replace("- ", "-"))
            );
        }
        let mut date_xml = String::new();
        if let Some(date) = &item.normalized_publication_date {
            let when = date.to_iso_string();
            if !when.is_empty() {
                date_xml = match item.publication_date.as_deref() {
                    Some(text) if !text.is_empty() => format!(
                        "\t\t\t\t\t\t<date type=\"published\" when=\"{when}\">{}</date>\n",
                        html_encode(text)
                    ),
                    _ => format!("\t\t\t\t\t\t<date type=\"published\" when=\"{when}\" />\n"),
                };
            }
        } else if let Some(text) = item.publication_date.as_deref() {
            date_xml = format!("\t\t\t\t\t\t<date>{}</date>\n", html_encode(text));
        }
        let mut volume_xml = String::new();
        if let Some(volume) = item.volume_block.as_deref() {
            volume_xml = format!(
                "\t\t\t\t\t\t<biblScope unit=\"volume\">{}</biblScope>\n",
                html_encode(volume)
            );
        }
        let mut issue_xml = String::new();
        if let Some(issue) = item.issue.as_deref() {
            if !java_compat() || item.book_title.is_none() {
                issue_xml = format!(
                    "\t\t\t\t\t\t<biblScope unit=\"issue\">{}</biblScope>\n",
                    html_encode(issue)
                );
            }
        }
        let mut page_xml = String::new();
        if let Some(pages) = item.page_range.as_deref() {
            let parts: Vec<&str> = pages.split("--").collect();
            page_xml = if parts.len() == 2 {
                format!(
                    "\t\t\t\t\t\t<biblScope unit=\"page\" from=\"{}\" to=\"{}\" />\n",
                    html_encode(parts[0]),
                    html_encode(parts[1])
                )
            } else {
                format!(
                    "\t\t\t\t\t\t<biblScope unit=\"page\">{}</biblScope>\n",
                    html_encode(pages)
                )
            };
        }
        let mut place_xml = String::new();
        let place = if item.book_title.is_some() {
            item.publisher_place.as_deref()
        } else {
            item.location
                .as_deref()
                .or(item.publisher_place.as_deref())
        };
        if let Some(place) = place {
            place_xml = format!(
                "\t\t\t\t\t\t<pubPlace>{}</pubPlace>\n",
                html_encode(place)
            );
        }
        if item.book_title.is_some() {
            out.push_str(&publisher_xml);
            out.push_str(&date_xml);
            out.push_str(&volume_xml);
            out.push_str(&issue_xml);
            out.push_str(&page_xml);
            out.push_str(&place_xml);
        } else if item.journal.is_some() || item.serie_title.is_some() {
            out.push_str(&volume_xml);
            out.push_str(&issue_xml);
            out.push_str(&page_xml);
            out.push_str(&date_xml);
            out.push_str(&publisher_xml);
            out.push_str(&place_xml);
        } else {
            out.push_str(&date_xml);
            out.push_str(&publisher_xml);
            out.push_str(&volume_xml);
            out.push_str(&issue_xml);
            out.push_str(&page_xml);
            out.push_str(&place_xml);
        }
        out.push_str("\t\t\t\t\t</imprint>\n");
    } else {
        out.push_str("\t\t\t\t\t<imprint/>\n");
    }
    if let Some(institution) = item.institution.as_deref().filter(|value| !value.is_empty()) {
        out.push_str("\t\t\t\t\t<respStmt>\n");
        out.push_str(&format!(
            "\t\t\t\t\t\t<orgName>{}</orgName>\n",
            html_encode(&dehyphenize_line_break(institution))
        ));
        out.push_str("\t\t\t\t\t</respStmt>\n");
    }
    out.push_str("\t\t\t\t</monogr>\n");
    if let Some(book_type) = item.book_type.as_deref().filter(|value| !value.trim().is_empty()) {
        out.push_str(&format!(
            "\t\t\t\t<note type=\"report_type\">{}</note>\n",
            html_encode(&dehyphenize_line_break(book_type))
        ));
    }
    if let Some(note) = item.note.as_deref().filter(|note| !note.trim().is_empty()) {
        out.push_str(&format!("\t\t\t\t<note>{}</note>\n", html_encode(note)));
    }
    out.push_str("\t\t\t</biblStruct>\n");
}

/// `TEIFormatter.toTEIBack` reference list.
/// Render one section tree as a standalone `<div>` fragment (`toTEITextPiece`).
pub fn render_section(
    section: &crate::bodyassembly::Section,
    targets: &std::collections::HashMap<String, usize>,
    figure_count: usize,
    xmlns: bool,
    keep_unsolved_callout: bool,
) -> String {
    let mut out = String::new();
    let mut ref_counter = 0usize;
    write_section(
        &mut out,
        section,
        xmlns,
        &mut ref_counter,
        targets,
        figure_count,
        keep_unsolved_callout,
    );
    out
}

pub fn render_figure(figure: &grobid_core::data::Figure) -> Option<String> {
    figure_to_tei(figure, figure.id.as_deref().unwrap_or("0"))
}

pub fn render_figure_with_id(
    figure: &grobid_core::data::Figure,
    id: &str,
) -> Option<String> {
    figure_to_tei(figure, id)
}

pub fn to_tei_references(items: &[BiblioItem]) -> String {
    let mut out = String::new();
    out.push_str("\t\t\t<div type=\"references\">\n");
    if items.is_empty() {
        out.push_str("\n\t\t\t\t<listBibl/>\n");
        out.push_str("\t\t\t</div>\n");
        return out;
    }
    out.push_str("\t\t\t\t<listBibl>\n");
    for (index, item) in items.iter().enumerate() {
        write_reference(&mut out, item, index);
    }
    out.push_str("\t\t\t\t</listBibl>\n\t\t\t</div>\n");
    out
}

/// `TEIFormatter.toTEIBody` for the section tree.
pub fn to_tei_body(
    sections: &[crate::bodyassembly::Section],
    targets: &std::collections::HashMap<String, usize>,
    back: &str,
) -> String {
    to_tei_body_full(sections, targets, back, &[], &[], &[])
}

pub fn to_tei_body_full(
    sections: &[crate::bodyassembly::Section],
    targets: &std::collections::HashMap<String, usize>,
    back: &str,
    figures: &[grobid_core::data::Figure],
    tables: &[grobid_core::data::Table],
    notes: &[Note],
) -> String {
    let mut out = String::new();
    if sections.is_empty() && figures.is_empty() && tables.is_empty() {
        out.push_str("\t\t<body/>\n");
        if !back.is_empty() {
            out.push_str("\t\t<back>\n");
            out.push_str(back);
            out.push_str("\t\t</back>\n");
        }
        return out;
    }
    out.push_str("\t\t<body>\n");
    let mut ref_counter = 0usize;
    let figure_count = figures
        .iter()
        .filter(|figure| figure.is_complete_for_tei())
        .count();
    for (index, section) in sections.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        write_section(
            &mut out,
            section,
            true,
            &mut ref_counter,
            targets,
            figure_count,
            true,
        );
    }
    let mut figure_index = 0usize;
    for figure in figures.iter().filter(|figure| figure.is_complete_for_tei()) {
        if let Some(figure) = figure_to_tei(figure, &figure_index.to_string()) {
            out.push_str(&figure);
            out.push('\n');
        }
        figure_index += 1;
    }
    let mut table_index = 0usize;
    for table in tables.iter().filter(|table| table.is_complete_for_tei()) {
        if let Some(table) = table_to_tei(table, &table_index.to_string()) {
            out.push_str(&table);
            out.push('\n');
        }
        table_index += 1;
    }
    while out.ends_with('\n') {
        out.pop();
    }
    out.push('\n');
    if !notes.is_empty() {
        write_notes(&mut out, notes);
    }
    out.push_str("\t\t</body>\n");
    if !back.is_empty() {
        out.push_str("\t\t<back>\n");
        out.push_str(back);
        out.push_str("\t\t</back>\n");
    }
    out
}

fn caption_marker(caption: &str) -> String {
    let caption = caption.trim();
    for marker in ["Figure.", "Fig."] {
        if let Some(position) = caption.rfind(marker) {
            return caption[position..].trim().to_string();
        }
    }
    if let Some(position) = caption.rfind(" 1: ") {
        return format!("Figure. {}", caption[position + 1..].trim());
    }
    caption.to_string()
}

fn figure_to_tei(figure: &grobid_core::data::Figure, id: &str) -> Option<String> {
    if !figure.is_complete_for_tei() {
        return None;
    }
    let mut out = format!(
        "<figure xmlns=\"http://www.tei-c.org/ns/1.0\" xml:id=\"fig_{}\">",
        html_encode(id)
    );
    if !figure.header.trim().is_empty() {
        out.push_str(&format!(
            "<head>{}</head>",
            html_encode(&grobid_core::unicode::normalize_space(&figure.header))
        ));
    }
    if !figure.label.trim().is_empty() {
        out.push_str(&format!(
            "<label>{}</label>",
            html_encode(&grobid_core::unicode::normalize_space(&figure.label))
        ));
    }
    if !figure.caption.trim().is_empty() {
        let caption = if let Some(labelled) = figure.labeled_caption.as_deref() {
            let clusters = crate::tokenization::cluster_with_features(
                labelled,
                &figure.caption_layout_tokens,
            );
            let mut text = String::new();
            for cluster in clusters {
                if std::env::var_os("GROBID_TRACE_CAPTION").is_some() {
                    eprintln!("CAP {} {:?}", cluster.label, crate::bodyassembly::spaced_text(&cluster).chars().take(50).collect::<String>());
                }
                if cluster.label == "<citation_marker>" {
                    continue;
                }
                text.push_str(&crate::bodyassembly::spaced_text(&cluster));
            }
            text
        } else {
            grobid_core::unicode::normalize_space(&figure.caption)
        };
        out.push_str(&format!(
            "<figDesc>{}</figDesc>",
            xml_text(&caption_marker(&caption))
        ));
    }
    out.push_str("</figure>");
    Some(out)
}

fn table_to_tei(table: &grobid_core::data::Table, id: &str) -> Option<String> {
    if !table.is_complete_for_tei() {
        return None;
    }
    let mut out = format!(
        "<figure xmlns=\"http://www.tei-c.org/ns/1.0\" type=\"table\" xml:id=\"tab_{}\">",
        html_encode(id)
    );
    if !table.figure.header.trim().is_empty() {
        out.push_str(&format!(
            "<head>{}</head>",
            html_encode(&grobid_core::unicode::normalize_space(&table.figure.header))
        ));
    }
    if !table.figure.label.trim().is_empty() {
        out.push_str(&format!(
            "<label>{}</label>",
            html_encode(&grobid_core::unicode::normalize_space(&table.figure.label))
        ));
    }
    if !table.figure.caption.trim().is_empty() {
        out.push_str(&format!(
            "<figDesc>{}</figDesc>",
            xml_text(grobid_core::unicode::normalize_space(&table.figure.caption).trim())
        ));
    }
    out.push_str(&crate::table::to_tei_rows(&table.content_tokens));    out.push_str("</figure>");
    Some(out)
}

pub fn to_tei_body_with_back(
    sections: &[crate::bodyassembly::Section],
    back: &str,
    targets: &std::collections::HashMap<String, usize>,
) -> String {
    to_tei_body(sections, targets, back)
}

/// Header plus a serialized body, closing `<text>` and `<TEI>`.
pub fn to_tei_document(
    biblio: &BiblioItem,
    language: Option<&str>,
    doc: &Document,
    body: &str,
) -> String {
    let header = to_tei_header_impl(biblio, language, doc, true);
    let marker = "\t</text>\n</TEI>\n";
    if let Some(position) = header.rfind(marker) {
        let mut out = header[..position].to_string();
        out.push_str(body);
        out.push_str(marker);
        out
    } else {
        header
    }
}

/// Repairs the whitespace and truncation patterns that PDF line wrapping
/// leaves in a funder name.  Only used by the corrected profile.
fn normalize_funder_name(value: &str) -> Option<String> {
    let mut name = value.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let chars: Vec<char> = name.chars().collect();
    let mut repaired = String::with_capacity(name.len());
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        repaired.push(ch);
        index += 1;
        if ch != '-' {
            continue;
        }
        let mut next = index;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        if next < chars.len() && chars[next].is_ascii_lowercase() {
            // `Develop- ment` / `High- end`: the hyphen was a line-break
            // artifact, so drop the whitespace that followed it.
            index = next;
        } else if next > index {
            repaired.push(' ');
            index = next;
        }
    }
    name = repaired;
    if let Some(open) = name.find('(') {
        if !name[open..].contains(')') {
            name.truncate(open);
        }
    }
    let mut spaced = String::with_capacity(name.len());
    let chars: Vec<char> = name.chars().collect();
    for (index, ch) in chars.iter().copied().enumerate() {
        spaced.push(ch);
        if ch == ')' {
            if let Some(next) = chars.get(index + 1) {
                if next.is_ascii_alphanumeric() {
                    spaced.push(' ');
                }
            }
        }
    }
    let name = spaced
        .trim()
        .trim_end_matches([',', ';', ':', '-'])
        .trim()
        .to_string();
    if name.len() < 2 {
        return None;
    }
    const COUNTRY_ONLY: &[&str] = &[
        "china",
        "pakistan",
        "india",
        "japan",
        "germany",
        "france",
        "usa",
        "united states",
        "united kingdom",
        "uk",
    ];
    if COUNTRY_ONLY
        .iter()
        .any(|country| name.eq_ignore_ascii_case(country))
    {
        return None;
    }
    Some(name)
}

/// `TEIFormatter.toTEIHeader` funder block: one `<funder>` per distinct
/// funder, carrying the identifiers of the non-empty fundings attached to it.
fn write_header_funders(out: &mut String, biblio: &BiblioItem) {
    if biblio.fundings.is_empty() {
        return;
    }
    let mut groups: Vec<(Option<String>, Vec<&grobid_core::data::Funding>)> = Vec::new();
    for funding in &biblio.fundings {
        let name = funding
            .funder
            .as_ref()
            .and_then(|funder| funder.full_name.clone());
        let name = if java_compat() {
            name
        } else {
            name.as_deref().and_then(normalize_funder_name)
        };
        if let Some((_, group)) = groups
            .iter_mut()
            .find(|(existing, _)| existing.as_deref() == name.as_deref())
        {
            group.push(funding);
        } else {
            groups.push((name, vec![funding]));
        }
    }
    for (name, group) in groups {
        if !java_compat()
            && name
                .as_deref()
                .map(|value| value.trim().is_empty() || value.eq_ignore_ascii_case("unknown"))
                .unwrap_or(true)
        {
            continue;
        }
        let mut funder = group
            .first()
            .and_then(|funding| funding.funder.clone())
            .unwrap_or_else(|| grobid_core::data::Funder::new_with_name("unknown"));
        if !java_compat() {
            if let Some(name) = name {
                funder.full_name = Some(name);
            }
        }
        let mut piece = funder.to_tei(4);
        let mut references = String::new();
        for funding in group {
            if funding.is_non_empty_funding() {
                let identifier = funding
                    .identifier
                    .clone()
                    .unwrap_or_else(|| format!("_{}", &grobid_core::utilities::get_key()[..7]));
                references.push_str(" #");
                references.push_str(&identifier);
            }
        }
        if !references.is_empty() {
            piece = piece.replace(
                "<funder>",
                &format!("<funder ref=\"{}\">", references.trim()),
            );
        }
        out.push_str(&piece);
    }
}

/// `TEIFormatter.toTEIHeader` for a parsed header. Coordinates, synthetic xml
/// ids and discarded-text notes are off in the default configuration used by
/// the parity lanes.
pub fn to_tei_header(biblio: &BiblioItem, language: Option<&str>, doc: &Document) -> String {
    to_tei_header_impl(biblio, language, doc, false)
}

fn to_tei_header_impl(
    biblio: &BiblioItem,
    language: Option<&str>,
    _doc: &Document,
    fulltext: bool,
) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(
        "<TEI xml:space=\"preserve\" xmlns=\"http://www.tei-c.org/ns/1.0\" \n\
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \n\
         xsi:schemaLocation=\"http://www.tei-c.org/ns/1.0 ",
    );
    out.push_str(SCHEMA_XSD_LOCATION);
    out.push_str("\"\n xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n");
    if let Some(language) = language {
        out.push_str(&format!("\t<teiHeader xml:lang=\"{language}\">"));
    } else {
        out.push_str("\t<teiHeader>");
    }
    out.push_str("\n\t\t<fileDesc>\n\t\t\t<titleStmt>\n\t\t\t\t<title level=\"a\" type=\"main\">");
    if let Some(title) = biblio.title.as_deref() {
        out.push_str(&html_encode(title));
    }
    out.push_str("</title>\n");
    write_header_funders(&mut out, biblio);
    out.push_str("\t\t\t</titleStmt>\n");
    write_publication_stmt(&mut out, biblio);
    out.push_str("\t\t\t<sourceDesc>\n\t\t\t\t<biblStruct");
    if let Some(status) = biblio.status.as_deref() {
        out.push_str(&format!(" status=\"{status}\""));
    }
    out.push_str(">\n\t\t\t\t\t<analytic>\n");
    write_author_block(&mut out, biblio, 6);
    if let Some(title) = biblio.title.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t\t<title level=\"a\" type=\"main\">{}</title>\n",
            html_encode(title)
        ));
    }
    out.push_str("\t\t\t\t\t</analytic>\n");
    write_monogr(&mut out, biblio);
    write_ids(&mut out, biblio);
    if let Some(submission) = biblio.submission.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<note type=\"submission\">{}</note>\n",
            html_encode(submission)
        ));
    }
    if let Some(dedication) = biblio.dedication.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<note type=\"dedication\">{}</note>\n",
            html_encode(dedication)
        ));
    }
    if let Some(note) = biblio.note.as_deref() {
        out.push_str(&format!(
            "\t\t\t\t\t<note>{}</note>\n",
            html_encode(note)
        ));
    }
    out.push_str("\t\t\t\t</biblStruct>\n");
    if let Some(uri) = biblio.uri.as_deref() {
        out.push_str(&format!("\t\t\t\t<ref target=\"{}\" />\n", html_encode(uri)));
    }
    out.push_str("\t\t\t</sourceDesc>\n");
    out.push_str("\t\t</fileDesc>\n");
    out.push_str("\t\t<encodingDesc>\n\t\t\t<appInfo>\n");
    out.push_str(&format!(
        "\t\t\t\t<application version=\"{VERSION}\" ident=\"GROBID\" when=\"{}\">\n",
        iso_now()
    ));
    out.push_str("\t\t\t\t\t<desc>GROBID - A machine learning software for extracting information from scholarly documents</desc>\n");
    out.push_str(&format!(
        "\t\t\t\t\t<label type=\"revision\">{REVISION}</label>\n"
    ));
    out.push_str(&format!(
        "\t\t\t\t\t<label type=\"parameters\">{DEFAULT_PARAMETERS}</label>\n"
    ));
    out.push_str("\t\t\t\t\t<ref target=\"https://github.com/kermitt2/grobid\"/>\n");
    out.push_str("\t\t\t\t</application>\n\t\t\t</appInfo>\n\t\t</encodingDesc>\n");
    out.push_str("\t\t<profileDesc>\n");
    write_keywords(&mut out, biblio);
    let abstract_text = biblio.abstract_.as_deref();
    match abstract_text {
        Some(text) if !text.is_empty() => {
            out.push_str("\t\t\t<abstract>\n");
            let structured = fulltext
                && biblio
                    .labeled_abstract
                    .as_deref()
                    .map(|value| !value.trim().is_empty())
                    .unwrap_or(false)
                && !biblio.abstract_tokens.is_empty();
            if structured {
                let sections = crate::bodyassembly::assemble(
                    biblio.labeled_abstract.as_deref().unwrap_or(""),
                    &biblio.abstract_tokens,
                    &[],
                );
                let targets = std::collections::HashMap::new();
                let mut ref_counter = 0usize;
                for section in &sections {
                    write_section(
                        &mut out,
                        section,
                        true,
                        &mut ref_counter,
                        &targets,
                        0,
                        false,
                    );
                }
            } else {
                let text = if fulltext {
                    xml_text(text)
                } else {
                    html_encode(text)
                };
                out.push_str(&format!("\t\t\t\t<p>{text}</p>"));
            }
            out.push_str("\n\t\t\t</abstract>\n");
        }
        _ => out.push_str("\t\t\t<abstract/>\n"),
    }
    out.push_str("\t\t</profileDesc>\n");
    let has_revision = biblio.a_year.is_some()
        || biblio.s_year.is_some()
        || biblio.normalized_submission_date.is_some();
    if has_revision {
        out.push_str("\t\t<revisionDesc>\n");
        if let Some(date) = &biblio.normalized_submission_date {
            let when = date.to_iso_string();
            out.push_str(&format!(
                "\t\t\t\t<date type=\"submission\" when=\"{when}\" />\n"
            ));
        } else if let Some(submission) = biblio.submission.as_deref() {
            out.push_str(&format!(
                "\t\t\t<date type=\"submission\">{}</date>\n",
                html_encode(submission)
            ));
        }
        out.push_str("\t\t</revisionDesc>\n");
    }
    out.push_str("\t</teiHeader>\n");
    if let Some(language) = language {
        out.push_str(&format!("\t<text xml:lang=\"{language}\">\n"));
    } else {
        out.push_str("\t<text>\n");
    }
    out.push_str("\t</text>\n</TEI>\n");
    out
}

/// Minimal ISO date helper shared with callers that only have a raw header
/// date string.
pub fn normalized_date(value: &Date) -> String {
    value.to_iso_string()
}
