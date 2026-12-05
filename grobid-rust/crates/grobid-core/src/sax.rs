//! `org.grobid.core.sax` — XML readers that replace the Java SAX handlers.

use crate::data::{
    BiblioItem, DocumentNode, Metadata, PdfAnnotation, Person, St36Result,
};
use roxmltree::{Document, Node};

fn parse_document(xml: &str) -> Result<Document<'_>, String> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..roxmltree::ParsingOptions::default()
    };
    Document::parse_with_options(xml, options).map_err(|error| error.to_string())
}

fn text_of(node: Node<'_, '_>) -> String {
    node.text().unwrap_or("").trim().to_string()
}

fn child_text(node: Node<'_, '_>, names: &[&str]) -> Option<String> {
    for child in node.children().filter(|child| child.is_element()) {
        if names.iter().any(|name| child.tag_name().name().eq_ignore_ascii_case(name)) {
            let text = text_of(child);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn descendants_text(node: Node<'_, '_>, name: &str) -> Vec<String> {
    node.descendants()
        .filter(|child| child.is_element() && child.tag_name().name().eq_ignore_ascii_case(name))
        .map(text_of)
        .filter(|text| !text.is_empty())
        .collect()
}

/// `PDFMetadataSaxHandler` — `METADATA` block emitted by pdfalto.
pub fn parse_metadata(xml: &str) -> Result<Metadata, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    let root = doc.root_element();
    Ok(Metadata {
        title: child_text(root, &["TITLE"]),
        subject: child_text(root, &["SUBJECT"]),
        keywords: child_text(root, &["KEYWORDS"]),
        author: child_text(root, &["AUTHOR"]),
        creator: child_text(root, &["CREATOR"]),
        producer: child_text(root, &["PRODUCER"]),
        creation_date: child_text(root, &["CREATIONDATE"]),
        modification_date: child_text(root, &["MODIFICATIONDATE"]),
        pages: child_text(root, &["PAGES"]),
    })
}

/// `CountryCodeSaxParser` — returns `(country name, ISO code)` pairs.
pub fn parse_country_codes(xml: &str) -> Result<Vec<(String, String)>, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    for node in doc.descendants().filter(|node| node.is_element()) {
        let name = node.tag_name().name();
        if name.eq_ignore_ascii_case("country") {
            let code = node
                .attribute("code")
                .or_else(|| node.attribute("iso"))
                .unwrap_or("");
            let label = text_of(node);
            if !code.is_empty() && !label.is_empty() {
                entries.push((label, code.to_string()));
            }
        }
    }
    Ok(entries)
}

/// `PDFALTOAnnotationSaxHandler`.
pub fn parse_annotations(xml: &str) -> Result<Vec<PdfAnnotation>, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    let mut annotations = Vec::new();
    for node in doc.descendants().filter(|node| node.is_element()) {
        if !node.tag_name().name().eq_ignore_ascii_case("annotation") {
            continue;
        }
        let attribute = |name: &str| node.attribute(name).map(|value| value.to_string());
        let number = |name: &str| {
            node.attribute(name)
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        annotations.push(PdfAnnotation {
            page: node
                .attribute("page")
                .and_then(|value| value.parse::<i32>().ok())
                .unwrap_or(0),
            id: attribute("id"),
            kind: attribute("type").or_else(|| attribute("subtype")),
            content: child_text(node, &["content", "contents"]),
            x: number("x"),
            y: number("y"),
            width: number("width"),
            height: number("height"),
        });
    }
    Ok(annotations)
}

fn outline_children(node: Node<'_, '_>) -> Vec<DocumentNode> {
    let mut children = Vec::new();
    for child in node.children().filter(|child| child.is_element()) {
        if !child.tag_name().name().eq_ignore_ascii_case("outlineItem")
            && !child.tag_name().name().eq_ignore_ascii_case("outline")
        {
            continue;
        }
        let label = child
            .attribute("title")
            .map(|value| value.to_string())
            .or_else(|| child_text(child, &["title"]));
        let destination = child
            .attribute("dest")
            .map(|value| value.to_string())
            .or_else(|| child_text(child, &["dest"]));
        children.push(DocumentNode {
            label,
            destination,
            children: outline_children(child),
        });
    }
    children
}

/// `PDFALTOOutlineSaxHandler`.
pub fn parse_outline(xml: &str) -> Result<Vec<DocumentNode>, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    Ok(outline_children(doc.root_element()))
}

/// `ST36SaxParser` — USPTO ST.36 reference counts.
pub fn parse_st36(xml: &str) -> Result<St36Result, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    let root = doc.root_element();
    let mut result = St36Result::default();
    for node in root.descendants().filter(|node| node.is_element()) {
        let name = node.tag_name().name().to_lowercase();
        if name == "nplcit" {
            result.nb_npl_ref += 1;
            let text = node
                .descendants()
                .filter(|child| child.is_element() && child.tag_name().name().eq_ignore_ascii_case("text"))
                .map(text_of)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !text.is_empty() {
                if !result.ref_text.is_empty() {
                    result.ref_text.push('\n');
                }
                result.ref_text.push_str(&text);
            }
        } else if name == "patcit" {
            result.nb_patent_ref += 1;
        }
    }
    Ok(result)
}

fn crossref_person(node: Node<'_, '_>) -> Person {
    let given = child_text(node, &["given_name", "given-names"]).unwrap_or_default();
    let surname = child_text(node, &["surname"]).unwrap_or_default();
    let mut person = Person::new();
    let mut given_parts = given.split_whitespace();
    person.first_name = given_parts.next().map(|value| value.to_string());
    person.middle_name = {
        let rest: Vec<&str> = given_parts.collect();
        if rest.is_empty() {
            None
        } else {
            Some(rest.join(" "))
        }
    };
    person.last_name = (!surname.is_empty()).then_some(surname);
    person
}

/// `CrossrefSaxParser` / `CrossrefUnixrefSaxParser` — a best-effort mapping of
/// Crossref journal articles to `BiblioItem`.
pub fn parse_crossref(xml: &str) -> Result<Vec<BiblioItem>, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    for article in doc.descendants().filter(|node| node.is_element()) {
        let name = article.tag_name().name().to_lowercase();
        if name != "journal_article" && name != "journal-article" {
            continue;
        }
        let mut item = BiblioItem::new();
        item.title = child_text(article, &["title"]).or_else(|| {
            article
                .descendants()
                .find(|node| {
                    node.is_element() && node.tag_name().name().eq_ignore_ascii_case("title")
                })
                .map(text_of)
                .filter(|text| !text.is_empty())
        });
        item.journal = child_text(article, &["journal_title", "journal-title"]);
        item.doi = child_text(article, &["doi", "DOI"]).or_else(|| {
            article
                .descendants()
                .find(|node| {
                    node.is_element() && node.tag_name().name().eq_ignore_ascii_case("doi")
                })
                .map(text_of)
        });
        item.publication_date = child_text(article, &["year"]);
        item.volume_block = child_text(article, &["volume"]);
        item.issue = child_text(article, &["issue"]);
        item.page_range = child_text(article, &["first_page", "first-page"]);
        let authors: Vec<Person> = article
            .descendants()
            .filter(|node| {
                node.is_element()
                    && (node.tag_name().name().eq_ignore_ascii_case("person_name")
                        || node.tag_name().name().eq_ignore_ascii_case("person-name"))
            })
            .map(crossref_person)
            .collect();
        if !authors.is_empty() {
            item.full_authors = Some(authors);
        }
        if item.title.is_some() || item.doi.is_some() {
            items.push(item);
        }
    }
    Ok(items)
}

/// `TextSaxParser` — collect all character data under a named element.
pub fn collect_text(xml: &str, element: &str) -> Result<Vec<String>, String> {
    let doc = parse_document(xml).map_err(|error| error.to_string())?;
    Ok(descendants_text(doc.root_element(), element))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pdfalto_metadata() {
        let xml = "<METADATA><TITLE>T</TITLE><AUTHOR>A</AUTHOR><CREATOR>C</CREATOR></METADATA>";
        let metadata = parse_metadata(xml).unwrap();
        assert_eq!(metadata.title.as_deref(), Some("T"));
        assert_eq!(metadata.author.as_deref(), Some("A"));
    }

    #[test]
    fn parses_outline_tree() {
        let xml = "<outline><outlineItem title=\"One\" dest=\"1\"><outlineItem title=\"Two\"/></outlineItem></outline>";
        let nodes = parse_outline(xml).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].children.len(), 1);
    }

    #[test]
    fn parses_pdfalto_annotations() {
        let xml = "<root><annotation page=\"2\" type=\"Link\" x=\"1.5\" y=\"2.5\" \
                   width=\"3\" height=\"4\"><content>note</content></annotation></root>";
        let annotations = parse_annotations(xml).unwrap();
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].page, 2);
        assert_eq!(annotations[0].kind.as_deref(), Some("Link"));
        assert_eq!(annotations[0].content.as_deref(), Some("note"));
        assert!((annotations[0].x - 1.5).abs() < 1e-9);
    }

    #[test]
    fn counts_st36_references() {
        let xml = "<us-patent-grant><nplcit><text>Paper A</text></nplcit>\
                   <nplcit><text>Paper B</text></nplcit><patcit/></us-patent-grant>";
        let result = parse_st36(xml).unwrap();
        assert_eq!(result.nb_npl_ref, 2);
        assert_eq!(result.nb_patent_ref, 1);
        assert_eq!(result.ref_text, "Paper A\nPaper B");
    }

    #[test]
    fn parses_crossref_journal_article() {
        let xml = "<crossref><journal_article><title>Title</title><journal_title>J</journal_title>\
                   <doi>10.1/x</doi><year>2020</year>\
                   <person_name><given_name>Ada M</given_name><surname>Lovelace</surname></person_name>\
                   </journal_article></crossref>";
        let items = parse_crossref(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title.as_deref(), Some("Title"));
        assert_eq!(items[0].doi.as_deref(), Some("10.1/x"));
        assert_eq!(items[0].publication_date.as_deref(), Some("2020"));
        assert_eq!(items[0].full_authors.as_ref().unwrap()[0].last_name.as_deref(), Some("Lovelace"));
    }

    #[test]
    fn collects_element_text() {
        let xml = "<root><p>one</p><p>two</p></root>";
        assert_eq!(collect_text(xml, "p").unwrap(), vec!["one", "two"]);
    }
}
