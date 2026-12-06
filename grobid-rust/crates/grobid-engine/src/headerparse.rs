//! `org.grobid.core.engines.HeaderParser.resultExtraction` and the surrounding
//! author / affiliation post-processing for header TEI.

use crate::affiliation;
use crate::author;
use crate::callout::MarkerType;
use crate::features::FeatureFactory;
use grobid_core::data::{Affiliation, BiblioItem, Person};
use grobid_core::layout::LayoutToken;
use grobid_core::lexicon::Lexicon;
use grobid_core::unicode::normalize_space;
use grobid_crf::CrfModel;

pub struct HeaderModels<'a> {
    pub name_header: &'a CrfModel,
    pub affiliation: &'a CrfModel,
    pub date: &'a CrfModel,
}

fn cluster_tokens(cluster: &crate::tokenization::TaggingTokenCluster) -> Vec<LayoutToken> {
    cluster
        .containers
        .iter()
        .flat_map(|container| container.tokens.iter().cloned())
        .collect()
}

fn content(tokens: &[LayoutToken]) -> String {
    let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
    normalize_space(&dehyphenize(&text))
}

fn content_raw(tokens: &[LayoutToken]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect()
}

/// `LayoutTokensUtil.dehyphenize`: drop a hyphen immediately followed by a line
/// break when the next token starts a word.
fn dehyphenize(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '-' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j] == '\n' || chars[j] == ' ' || chars[j] == '\t') {
                j += 1;
            }
            let has_newline = chars[i + 1..j].iter().any(|c| *c == '\n');
            if has_newline && j < chars.len() && chars[j].is_alphabetic() {
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn is_different(existing: &str, new: &str) -> bool {
    let a = existing.to_lowercase().replace(' ', "").trim().to_string();
    let b = new.to_lowercase().replace(' ', "").trim().to_string();
    a != b
}

fn is_different_not_included(existing: &str, new: &str) -> bool {
    let a = existing
        .to_lowercase()
        .replace(' ', "")
        .replace('-', "")
        .trim()
        .to_string();
    let b = new
        .to_lowercase()
        .replace(' ', "")
        .replace('-', "")
        .trim()
        .to_string();
    !(b == a || a.contains(&b))
}

/// `BiblioItem.cleanKeywords`
pub fn clean_keywords(input: &str) -> Option<String> {
    let mut res = normalize_space(input);
    let low = res.to_lowercase();
    if low.starts_with("keywords") {
        res = res[8..].to_string();
    } else if low.starts_with("key words")
        || low.starts_with("mots clés")
        || low.starts_with("mots cles")
    {
        res = res[9..].to_string();
    } else if low.starts_with("mots clefs") {
        res = res[10..].to_string();
    }
    res = res.trim().to_string();
    if res.starts_with(':') || res.starts_with('—') || res.starts_with('-') {
        res = res[1..].to_string();
    }
    if res.ends_with('.') {
        res.pop();
    }
    Some(res.trim().to_string())
}

/// `BiblioItem.segmentKeywords` reduced to the strings the TEI writer needs.
pub fn segment_keywords(input: &str) -> Vec<String> {
    let mut string = input.to_string();
    let mut prefix_len = 0;
    if string.starts_with("Categories and Subject Descriptors") {
        prefix_len = "Categories and Subject Descriptors".len();
    } else if string.starts_with("PACS Numbers") {
        prefix_len = "PACS Numbers".len();
    } else if string.starts_with("PACS") {
        prefix_len = 3;
    }
    if prefix_len > 0 {
        string = string[prefix_len..].trim().to_string();
        if string.starts_with(':') {
            string = string[1..].to_string();
        }
    }

    let separators = [";", "■", "•", "ㆍ", "Á", "\n", ",", ".", ":", "/", "|"];
    for separator in separators {
        let parts: Vec<&str> = string
            .split(separator)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() > 2 {
            let mut result = Vec::new();
            for part in parts {
                let mut part = part.to_string();
                if part.starts_with(':') {
                    part = part[1..].to_string();
                }
                let mut secondary = false;
                for alt in ["•", "■"] {
                    let subs: Vec<&str> = part
                        .split(alt)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if subs.len() > 1 {
                        secondary = true;
                        for sub in subs {
                            result.push(normalize_space(sub));
                        }
                    }
                }
                if !secondary {
                    result.push(normalize_space(&part));
                }
            }
            return result;
        }
    }
    Vec::new()
}

/// `Person.deduplicate` — keep the most complete record per surname + first
/// initial, matching the Java pass closely enough for header output.
pub fn deduplicate(persons: Vec<Person>) -> Vec<Person> {
    let mut out: Vec<Person> = Vec::new();
    for person in persons {
        let Some(last) = person.last_name.as_deref().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let mut signature = last.to_lowercase();
        if let Some(first) = person.first_name.as_deref().filter(|s| !s.trim().is_empty()) {
            signature.push('_');
            signature.push_str(&first.chars().next().unwrap_or(' ').to_lowercase().to_string());
        }
        if let Some(pos) = out.iter().position(|existing| {
            let mut existing_sig = existing
                .last_name
                .as_deref()
                .unwrap_or("")
                .to_lowercase();
            if let Some(first) = existing.first_name.as_deref().filter(|s| !s.trim().is_empty()) {
                existing_sig.push('_');
                existing_sig.push_str(&first.chars().next().unwrap_or(' ').to_lowercase().to_string());
            }
            existing_sig == signature
        }) {
            // Keep the record carrying more name components.
            let old_score = [
                out[pos].first_name.is_some(),
                out[pos].middle_name.is_some(),
                out[pos].last_name.is_some(),
                out[pos].suffix.is_some(),
            ]
            .iter()
            .filter(|v| **v)
            .count();
            let new_score = [
                person.first_name.is_some(),
                person.middle_name.is_some(),
                person.last_name.is_some(),
                person.suffix.is_some(),
            ]
            .iter()
            .filter(|v| **v)
            .count();
            if new_score > old_score {
                let mut merged = person;
                merged.markers.extend(out[pos].markers.iter().cloned());
                merged.affiliations.append(&mut out[pos].affiliations);
                out[pos] = merged;
            } else {
                out[pos].markers.extend(person.markers.iter().cloned());
                if !crate::tei::java_compat() {
                    for affiliation in person.affiliations {
                        out[pos].add_affiliation(&affiliation);
                    }
                }
            }
        } else {
            out.push(person);
        }
    }
    out
}

fn email_variants(first: Option<&str>, last: Option<&str>) -> Vec<String> {
    let mut variants = Vec::new();
    if let Some(last) = last {
        variants.push(last.to_string());
        if let Some(first) = first {
            variants.push(format!("{first} {last}"));
            variants.push(format!("{last} {first}"));
            if first.chars().count() > 1 {
                let initial = first.chars().next().unwrap();
                variants.push(format!("{initial} {last}"));
                variants.push(format!("{last} {initial}"));
            }
            if last.chars().count() > 1 {
                let initial = last.chars().next().unwrap();
                variants.push(format!("{first} {initial}"));
            }
        }
    } else if let Some(first) = first {
        variants.push(first.to_string());
    }
    variants
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for i in 0..a.len() {
        current[0] = i + 1;
        for j in 0..b.len() {
            let cost = usize::from(a[i] != b[j]);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// `BiblioItem.attachAffiliations` as shipped in the 0.9.1 jar. The jar has no
/// `AuthorAffiliationAssigner`: only single-affiliation/single-author
/// distribution and a marker search in the raw author string.
fn fill_missing_affiliation_strings(
    groups: &[Vec<LayoutToken>],
    affiliations: &mut [Affiliation],
) {
    for (index, group) in groups.iter().enumerate() {
        let Some(affiliation) = affiliations.get_mut(index) else {
            continue;
        };
        if affiliation.affiliation_string.is_some() {
            continue;
        }
        let text = content(group);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let text = affiliation
            .marker
            .as_deref()
            .and_then(|marker| text.strip_prefix(marker))
            .map(str::trim_start)
            .unwrap_or(text);
        affiliation.affiliation_string = Some(text.to_string());
        if affiliation
            .raw_affiliation_string
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_none()
        {
            affiliation.raw_affiliation_string = Some(text.to_string());
        }
    }
}

fn marker_parts(markers: &[String]) -> Vec<String> {
    let mut parts = Vec::new();
    for raw in markers {
        for part in raw.split(|ch: char| ch == ',' || ch == ';' || ch.is_whitespace()) {
            let marker = part.trim_matches('*').trim();
            if !marker.is_empty() && !parts.iter().any(|existing| existing == marker) {
                parts.push(marker.to_string());
            }
        }
    }
    parts
}

fn link_affiliations_by_markers(persons: &mut [Person], affiliations: &mut [Affiliation]) {
    for person in persons.iter_mut() {
        for marker in marker_parts(&person.markers) {
            let Some(index) = affiliations.iter().position(|affiliation| {
                affiliation
                    .marker
                    .as_deref()
                    .map(|value| value.trim_matches('*') == marker)
                    .unwrap_or(false)
            }) else {
                continue;
            };
            if person.affiliations.iter().any(|affiliation| {
                affiliation
                    .marker
                    .as_deref()
                    .map(|value| value.trim_matches('*') == marker)
                    .unwrap_or(false)
            }) {
                continue;
            }
            affiliations[index].fail_affiliation = false;
            let affiliation = affiliations[index].clone();
            person.add_affiliation(&affiliation);
        }
    }
}

fn attach_affiliations(
    persons: &mut [Person],
    affiliations: &mut [Affiliation],
    original_authors: &str,
) {
    if persons.is_empty() || affiliations.is_empty() {
        return;
    }
    if affiliations.len() == 1 {
        affiliations[0].fail_affiliation = false;
        let affiliation = affiliations[0].clone();
        for person in persons.iter_mut() {
            person.add_affiliation(&affiliation);
        }
        return;
    }
    if persons.len() == 1 {
        for affiliation in affiliations.iter_mut() {
            affiliation.fail_affiliation = false;
            persons[0].add_affiliation(affiliation);
        }
        return;
    }
    if !affiliations
        .iter()
        .any(|affiliation| affiliation.marker.as_deref().map(|m| !m.is_empty()).unwrap_or(false))
    {
        return;
    }

    let original: Vec<char> = original_authors.chars().collect();
    let original_lower: Vec<char> = original_authors.to_lowercase().chars().collect();
    for affiliation_index in 0..affiliations.len() {
        if affiliation_index > 60 {
            break;
        }
        let Some(marker) = affiliations[affiliation_index]
            .marker
            .as_deref()
            .filter(|marker| !marker.is_empty())
            .map(|marker| marker.to_string())
        else {
            continue;
        };
        let marker: Vec<char> = marker.chars().collect();
        let mut from = 0usize;
        let mut winners: Vec<usize> = Vec::new();
        while let Some(relative) = find_chars(&original, &marker, from) {
            let ind = relative;
            let mut bad = false;
            if marker.len() == 1 {
                let first = marker[0];
                if first.is_ascii_digit() {
                    if ind > 1 && original[ind - 1].is_ascii_digit() {
                        bad = true;
                    }
                    if ind + 1 < original.len() && original[ind + 1].is_ascii_digit() {
                        bad = true;
                    }
                } else if first.is_alphabetic() {
                    if ind > 1 && original[ind - 1].is_alphabetic() {
                        bad = true;
                    }
                    if ind + 1 < original.len() && original[ind + 1].is_alphabetic() {
                        bad = true;
                    }
                } else if first == '*' {
                    if ind > 1 && original[ind - 1] == '*' {
                        bad = true;
                    }
                    if ind + 1 < original.len() && original[ind + 1] == '*' {
                        bad = true;
                    }
                }
            }
            if marker.len() == 2 && marker[0] == '*' && marker[1] == '*' {
                if ind > 2 && original[ind - 1] == '*' && original[ind - 2] == '*' {
                    bad = true;
                }
                if ind + 2 < original.len()
                    && original[ind + 1] == '*'
                    && original[ind + 2] == '*'
                {
                    bad = true;
                }
                if ind > 1
                    && ind + 1 < original.len()
                    && original[ind - 1] == '*'
                    && original[ind + 1] == '*'
                {
                    bad = true;
                }
            }
            if !bad {
                let mut best: Option<usize> = None;
                let mut best_distance = 1000i64;
                let mut ind2: i64 = -1;
                for (person_index, person) in persons.iter().enumerate() {
                    if winners.contains(&person_index) {
                        continue;
                    }
                    let Some(last_name) = person.last_name.as_deref() else {
                        continue;
                    };
                    let last_name: Vec<char> = last_name.to_lowercase().chars().collect();
                    if last_name.is_empty() {
                        continue;
                    }
                    let start = (ind2 + 1).max(0) as usize;
                    let found = find_chars(&original_lower, &last_name, start);
                    if let Some(found) = found {
                        ind2 = found as i64;
                        let distance = (ind as i64 - (ind2 + last_name.len() as i64)).abs();
                        if distance < best_distance {
                            best = Some(person_index);
                            best_distance = distance;
                        }
                    }
                }
                if let Some(best) = best {
                    affiliations[affiliation_index].fail_affiliation = false;
                    let affiliation = affiliations[affiliation_index].clone();
                    persons[best].add_affiliation(&affiliation);
                    winners.push(best);
                }
                from = ind + 1;
            } else {
                from = ind + 1;
            }
            if ind > original.len() || ind > 1000 {
                break;
            }
        }
    }
}

fn find_chars(haystack: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + from)
}

/// `HeaderParser.resultExtraction` plus the author/affiliation post-processing
/// from `processingHeaderSection`.
pub fn parse_header(
    labelled: &str,
    tokens: &[LayoutToken],
    models: &HeaderModels<'_>,
    lexicon: &Lexicon,
) -> BiblioItem {
    let mut biblio = BiblioItem::new();
    biblio.status = Some("extracted".to_string());

    let clusters: Vec<crate::tokenization::TaggingTokenCluster> =
        crate::tokenization::cluster_with_features(labelled, tokens);
    let mut author_segments: Vec<Vec<LayoutToken>> = Vec::new();
    let mut current_author: Vec<LayoutToken> = Vec::new();
    let mut affiliation_groups: Vec<(Vec<LayoutToken>, Option<usize>, usize)> = Vec::new();
    let mut emails: Vec<String> = Vec::new();

    for (cluster_index, cluster) in clusters.iter().enumerate() {
        let label = cluster.label.as_str();
        let cluster_tokens = cluster_tokens(&cluster);
        let text = content(&cluster_tokens);
        let raw = content_raw(&cluster_tokens);
        match label {
            "<title>" => {
                if biblio.title.is_none() {
                    biblio.title = Some(text);
                }
            }
            "<author>" => {
                if !current_author.is_empty() {
                    author_segments.push(std::mem::take(&mut current_author));
                }
                current_author = cluster_tokens.clone();
                biblio.authors = Some(match biblio.authors.take() {
                    None => raw,
                    Some(existing) => format!("{existing}\t{raw}"),
                });
            }
            "<affiliation>" | "<address>" => {
                if label == "<affiliation>" || affiliation_groups.is_empty() {
                    let preceding = if current_author.is_empty() {
                        None
                    } else {
                        Some(author_segments.len())
                    };
                    affiliation_groups.push((
                        cluster_tokens.clone(),
                        preceding,
                        cluster_index,
                    ));
                } else if let Some((last, _, _)) = affiliation_groups.last_mut() {
                    last.extend(cluster_tokens.iter().cloned());
                }
                let target = if label == "<affiliation>" {
                    &mut biblio.affiliation
                } else {
                    &mut biblio.address
                };
                *target = Some(match target.take() {
                    None => text,
                    Some(existing) => format!("{existing} ; {text}"),
                });
            }
            "<date>" => {
                let longer = biblio
                    .publication_date
                    .as_ref()
                    .map(|current| current.len() < raw.len())
                    .unwrap_or(true);
                if longer {
                    biblio.publication_date = Some(raw);
                }
            }
            "<abstract>" => {
                if biblio.abstract_.is_none() {
                    biblio.abstract_ = Some(text);
                    biblio.abstract_tokens = cluster_tokens.clone();
                }
            }
            "<keyword>" => {
                biblio.keyword = Some(match biblio.keyword.take() {
                    None => text,
                    Some(existing) => format!("{existing} \n {text}"),
                });
            }
            "<email>" => {
                let raw = raw.to_lowercase();
                emails.push(raw.clone());
                biblio.email = Some(match biblio.email.take() {
                    None => raw,
                    Some(existing) => format!("{existing}\t{raw}"),
                });
            }
            "<pubnum>" => {
                let previous = biblio.pubnum.clone();
                if previous
                    .as_deref()
                    .map(|p| is_different_not_included(p, &text))
                    .unwrap_or(true)
                {
                    biblio.pubnum = Some(text);
                    biblio.check_identifier();
                    if let Some(p) = previous {
                        biblio.pubnum = Some(p);
                    }
                } else {
                    biblio.pubnum = Some(text);
                    biblio.check_identifier();
                }
            }
            "<note>" => biblio.set_note_or_concatenate_if_not_empty(&text),
            "<funding>" => {
                biblio.funding = Some(match biblio.funding.take() {
                    None => text,
                    Some(existing) => format!("{existing} {text}"),
                });
            }
            "<submission>" => {
                biblio.submission = Some(match biblio.submission.take() {
                    None => text,
                    Some(existing) => format!("{existing} {text}"),
                })
            }
            "<copyright>" => {
                biblio.copyright = Some(match biblio.copyright.take() {
                    None => text,
                    Some(existing) => format!("{existing} {text}"),
                })
            }
            "<availability>" => {
                biblio.availability_stmt = Some(match biblio.availability_stmt.take() {
                    None => text,
                    Some(existing) => format!("{existing} \n {text}"),
                })
            }
            "<conflict>" => {
                biblio.conflict_stmt = Some(match biblio.conflict_stmt.take() {
                    None => text,
                    Some(existing) => format!("{existing} \n {text}"),
                })
            }
            "<contribution>" => {
                biblio.contribution_stmt = Some(match biblio.contribution_stmt.take() {
                    None => text,
                    Some(existing) => format!("{existing} \n {text}"),
                })
            }
            "<web>" => {
                biblio.web = Some(match biblio.web.take() {
                    None => raw,
                    Some(existing) => format!("{existing}{raw}"),
                })
            }
            "<page>" => {
                if biblio.page_range.is_none() {
                    biblio.page_range = Some(text);
                }
            }
            "<publisher>" => {
                if biblio.publisher.is_none() {
                    biblio.publisher = Some(text);
                }
            }
            "<journal>" => {
                if biblio.journal.is_none() {
                    biblio.journal = Some(text);
                }
            }
            "<editor>" => {
                biblio.editors = Some(match biblio.editors.take() {
                    None => raw,
                    Some(existing) => format!("{existing}\n{raw}"),
                })
            }
            "<phone>" => biblio.phone = Some(raw),
            "<meeting>" => {
                biblio.event = Some(match biblio.event.take() {
                    None => text,
                    Some(existing) => format!("{existing}, {text}"),
                })
            }
            "<doctype>" => biblio.document_type = Some(text),
            "<other>" => biblio.discarded_pieces_tokens.push(cluster_tokens),
            _ => {}
        }
    }
    if !current_author.is_empty() {
        author_segments.push(current_author);
    }

    // `cleanTitles`
    biblio.clean_titles();
    if let Some(title) = biblio.title.as_deref() {
        let mut temp = dehyphenize(title);
        temp = temp.trim().to_string();
        if temp.len() > 1 {
            if temp.starts_with('1') {
                temp = temp[1..].to_string();
            }
            temp = temp.trim().to_string();
        }
        biblio.title = Some(temp);
    }

    // authors
    let segment_count = author_segments.len();
    let mut persons: Vec<Person> = Vec::new();
    let mut authors_blocks: Vec<usize> = Vec::new();
    for (segment_index, segment) in author_segments.into_iter().enumerate() {
        let mut local = author::processing(&segment, true, models.name_header, lexicon);
        for _ in 0..local.len() {
            authors_blocks.push(segment_index);
        }
        persons.append(&mut local);
    }
    let mut filtered_persons = Vec::with_capacity(persons.len());
    let mut filtered_blocks = Vec::with_capacity(persons.len());
    for (person, block) in persons.into_iter().zip(authors_blocks) {
        if person
            .last_name
            .as_deref()
            .map(|last| !last.trim().is_empty())
            .unwrap_or(false)
        {
            filtered_persons.push(person);
            filtered_blocks.push(block);
        }
    }
    persons = filtered_persons;
    authors_blocks = filtered_blocks;
    // affiliations
    let groups: Vec<Vec<LayoutToken>> = affiliation_groups
        .iter()
        .map(|(tokens, _, _)| tokens.clone())
        .collect();
    let mut affiliations =
        affiliation::processing_layout_tokens(&groups, models.affiliation, lexicon);
    for (index, affiliation) in affiliations.iter_mut().enumerate() {
        if affiliation.key.is_none() {
            affiliation.key = Some(format!("aff{index}"));
        }
    }

    // `HeaderParser.processingHeaderSection`: when the author clusters are
    // fragmented and the affiliation count matches the cluster count, link
    // each person to the affiliation of its own author block and drop the
    // standalone affiliation list.
    let has_marker = affiliations
        .iter()
        .any(|affiliation| affiliation.marker.as_deref().map(|m| !m.is_empty()).unwrap_or(false));
    let mut attached = false;
    if segment_count > 1 && !has_marker && affiliations.len() == segment_count {
        for (person, block) in persons.iter_mut().zip(authors_blocks.iter().copied()) {
            if let Some(affiliation) = affiliations.get(block) {
                person.add_affiliation(affiliation);
            }
        }
        affiliations.clear();
        attached = true;
    }

    // `BiblioItem.attachAffiliations` from the 0.9.1 jar: trivial distribution
    // first, then marker search in the original author string.
    if !attached {
        attach_affiliations(
            &mut persons,
            &mut affiliations,
            biblio.authors.as_deref().unwrap_or(""),
        );
    }
    if !crate::tei::java_compat() {
        fill_missing_affiliation_strings(&groups, &mut affiliations);
        link_affiliations_by_markers(&mut persons, &mut affiliations);
    }

    // `Person.deduplicate` runs after affiliation attachment in the jar.
    persons = deduplicate(persons);

    // Unlinked affiliations keep `failAffiliation=true` and are rendered as
    // standalone author blocks by `toTEIHeader`, matching Java.

    // Emails: `ClassicAuthorEmailAssigner` — local part matched against generated
    // name variants by Levenshtein distance, one email per author.
    if !emails.is_empty() && !persons.is_empty() {
        if emails.len() == 1 && persons.len() == 1 {
            persons[0].email = Some(emails[0].clone());
        } else {
            let mut winners: Vec<usize> = Vec::new();
            for email in &emails {
                let Some(at) = email.find('@') else { continue };
                let name = email[..at].to_lowercase();
                let mut max_dist = 1000usize;
                let mut best = None;
                for (index, person) in persons.iter().enumerate() {
                    if winners.contains(&index) {
                        continue;
                    }
                    for variant in email_variants(
                        person.first_name.as_deref(),
                        person.last_name.as_deref(),
                    ) {
                        let dist = levenshtein(&name, &variant.to_lowercase());
                        if dist < max_dist {
                            max_dist = dist;
                            best = Some(index);
                        }
                    }
                }
                if let Some(best) = best {
                    if max_dist < name.chars().count() / 2 {
                        persons[best].email = Some(email.clone());
                        winners.push(best);
                    }
                }
            }
        }
    }

    // Keywords
    if let Some(keyword) = biblio.keyword.clone() {
        let keyword = dehyphenize(&keyword);
        if let Some(cleaned) = clean_keywords(&keyword) {
            biblio.keyword = Some(cleaned.clone());
            let segmented = segment_keywords(&cleaned);
            if !segmented.is_empty() {
                biblio.keywords = Some(segmented);
            }
        }
    }

    biblio.full_authors = Some(persons);
    biblio.full_affiliations = Some(std::mem::take(&mut affiliations));

    // Normalise the raw publication date with the date parser.
    if biblio.normalized_publication_date.is_none() {
        if let Some(raw) = biblio.publication_date.clone() {
            let date_tokens = grobid_core::analyzer::tokenize_with_layout_token(&raw);
            if let Ok(dates) = crate::date::process(&date_tokens, models.date, lexicon) {
                if let Some(date) = dates.first() {
                    biblio.normalized_publication_date = Some(crate::date::to_core(date));
                }
            }
        }
    }
    biblio
}

// Keep the import used when callers only need marker typing.
#[allow(unused)]
fn _marker_type() -> MarkerType {
    MarkerType::Unknown
}

#[allow(unused)]
fn _factory(_: &FeatureFactory, _: &str) {}
