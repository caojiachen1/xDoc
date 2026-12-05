//! Port of `org.grobid.core.sax.PDFALTOSaxHandler`.
//!
//! The C++ side (`pdfalto`) stays as-is: it turns a PDF into ALTO with the exact
//! line/block/coordinate semantics GROBID's models were trained on. Everything
//! from the ALTO document onwards is what we reimplement.
//!
//! Read this next to `PDFALTOSaxHandler.java`. The Java handler is a SAX state
//! machine; the port walks the DOM in document order but keeps the same state
//! (`currentX/Y/Width/Height` are *sticky*: an attribute of 0 or an unchanged
//! value does not overwrite the previous one, and the value is `abs()`-ed).

use std::collections::HashMap;

use grobid_core::analyzer;
use grobid_core::layout::{Block, Document, LayoutToken, Page};
use grobid_core::unicode::{clean, normalise_text};

#[derive(Clone, Debug, Default)]
struct TextStyle {
    font_size: f64,
    font_name: Option<String>,
    font_color: Option<String>,
    bold: bool,
    italic: bool,
    subscript: bool,
    superscript: bool,
}

struct State {
    doc: Document,
    text_styles: HashMap<String, TextStyle>,
    current_page: i32,
    page: Page,
    block: Option<Block>,
    nb_tokens: usize,
    current_x: f64,
    current_y: f64,
    current_width: f64,
    current_height: f64,
    current_rotation: bool,
    current_offset: i32,
}

impl State {
    fn add_token(&mut self, mut token: LayoutToken) {
        token.offset = self.current_offset;
        self.current_offset += token.text.chars().count() as i32;
        token.block_ptr = self.doc.blocks.len() as i32;
        self.doc.tokenizations.push(token.clone());
        if let Some(block) = self.block.as_mut() {
            block.add_token(token);
        }
    }

    fn add_block(&mut self) {
        let Some(block) = self.block.take() else {
            return;
        };
        if block.is_null() || block.start_token == block.end_token {
            return;
        }
        let mut block = block;
        block.page = self.current_page;
        let index = self.doc.add_block(block);
        self.page.blocks.push(index);
    }
}

/// Parse an ALTO XML document into a GROBID `Document`.
pub fn parse_alto(xml: &str) -> Result<Document, String> {
    let tree = roxmltree::Document::parse(xml).map_err(|e| format!("ALTO parse error: {e}"))?;

    let mut state = State {
        doc: Document::new(),
        text_styles: HashMap::new(),
        current_page: 0,
        page: Page::default(),
        block: None,
        nb_tokens: 0,
        current_x: 0.0,
        current_y: 0.0,
        current_width: 0.0,
        current_height: 0.0,
        current_rotation: false,
        current_offset: 0,
    };

    for child in tree.root_element().children().filter(|n| n.is_element()) {
        visit(child, &mut state);
    }

    Ok(state.doc)
}

/// Depth-first walk with explicit enter/leave hooks, mirroring the SAX handler:
/// the interesting work happens on element *end* for `TextLine`, `TextBlock` and
/// `Page`, and on element *start* for `String`, `TextStyle` and `PrintSpace`.
fn visit(node: roxmltree::Node, state: &mut State) {
    match node.tag_name().name() {
        "Page" => {
            state.current_page += 1;
            state.page = Page::new(state.current_page);
            for attr in node.attributes() {
                match attr.name() {
                    "WIDTH" => state.page.width = attr.value().parse().unwrap_or(0.0),
                    "HEIGHT" => state.page.height = attr.value().parse().unwrap_or(0.0),
                    _ => {}
                }
            }
            for child in node.children().filter(|n| n.is_element()) {
                visit(child, state);
            }
            if state.block.is_some() {
                let token = LayoutToken::with_text("\n", state.current_page);
                state.add_token(token);
                state.add_block();
            }
            state.nb_tokens = 0;
            let page = std::mem::take(&mut state.page);
            state.doc.add_page(page);
        }
        "PrintSpace" => {
            for attr in node.attributes() {
                let value: f64 = attr.value().parse().unwrap_or(0.0);
                match attr.name() {
                    "HPOS" => {
                        if value != state.current_x && value != 0.0 {
                            state.current_x = value.abs();
                        }
                    }
                    "VPOS" => {
                        if value != state.current_y && value != 0.0 {
                            state.current_y = value.abs();
                        }
                    }
                    "WIDTH" => {
                        if value != state.current_width && value != 0.0 {
                            state.current_width = value.abs();
                        }
                    }
                    "HEIGHT" => {
                        if value != state.current_height && value != 0.0 {
                            state.current_height = value.abs();
                        }
                    }
                    _ => {}
                }
            }
            for child in node.children().filter(|n| n.is_element()) {
                visit(child, state);
            }
        }
        "TextBlock" => {
            let mut block = Block::new();
            block.start_token = state.doc.tokenizations.len() as i32;
            state.block = Some(block);
            state.nb_tokens = 0;
            for child in node.children().filter(|n| n.is_element()) {
                visit(child, state);
            }
            let token = LayoutToken::with_text("\n", state.current_page);
            state.add_token(token);
            state.add_block();
            state.nb_tokens = 0;
        }
        "TextLine" => {
            for child in node.children().filter(|n| n.is_element()) {
                visit(child, state);
            }
            let token = LayoutToken::with_text("\n", state.current_page);
            state.nb_tokens += 1;
            state.add_token(token);
        }
        "TextStyle" => {
            if let Some(id) = node.attribute("ID") {
                let mut style = TextStyle::default();
                for attr in node.attributes() {
                    match attr.name() {
                        "FONTFAMILY" => style.font_name = Some(attr.value().to_string()),
                        "FONTSIZE" => style.font_size = attr.value().parse().unwrap_or(0.0),
                        "FONTSTYLE" => {
                            let v = attr.value().to_lowercase();
                            if v.contains("subscript") {
                                style.subscript = true;
                            }
                            if v.contains("superscript") {
                                style.superscript = true;
                            }
                            if v.contains("bold") {
                                style.bold = true;
                            }
                            if v.contains("italic") {
                                style.italic = true;
                            }
                        }
                        "FONTCOLOR" => style.font_color = Some(attr.value().to_string()),
                        _ => {}
                    }
                }
                state.text_styles.insert(id.to_string(), style);
            }
        }
        "String" => handle_string(state, node),
        _ => {
            for child in node.children().filter(|n| n.is_element()) {
                visit(child, state);
            }
        }
    }
}

fn handle_string(state: &mut State, node: roxmltree::Node) {
    let mut content: Option<&str> = None;
    let mut font_id: Option<&str> = None;

    for attr in node.attributes() {
        let value = attr.value();
        match attr.name() {
            "CONTENT" => content = Some(value),
            "STYLEREFS" => font_id = Some(value),
            "rotation" => state.current_rotation = value != "0",
            "HPOS" => {
                let v: f64 = value.parse().unwrap_or(0.0);
                if v != state.current_x && v != 0.0 {
                    state.current_x = v.abs();
                }
            }
            "VPOS" => {
                let v: f64 = value.parse().unwrap_or(0.0);
                if v != state.current_y && v != 0.0 {
                    state.current_y = v.abs();
                }
            }
            "WIDTH" => {
                let v: f64 = value.parse().unwrap_or(0.0);
                if v != state.current_width && v != 0.0 {
                    state.current_width = v.abs();
                }
            }
            "HEIGHT" => {
                let v: f64 = value.parse().unwrap_or(0.0);
                if v != state.current_height && v != 0.0 {
                    state.current_height = v.abs();
                }
            }
            _ => {}
        }
    }

    let Some(content) = content else { return };
    let tok0 = clean(&trim_and_normalise_text(content));

    if state.block.is_none() {
        return;
    }
    if state.block.as_ref().unwrap().start_token == -1 {
        let start = state.doc.tokenizations.len() as i32;
        state.block.as_mut().unwrap().start_token = start;
    }
    if tok0.is_empty() {
        return;
    }

    let sub_tokens = analyzer::tokenize_normalised(&tok0);
    if sub_tokens.is_empty() {
        return;
    }

    let total_length: f64 = sub_tokens.iter().map(|t| utf16_len(t) as f64).sum();
    let mut prev_sub_width = 0.0;

    for sub in &sub_tokens {
        let sub_tok_width = if total_length == 0.0 {
            0.0
        } else {
            state.current_width * (utf16_len(sub) as f64 / total_length)
        };
        let sub_tok_x = state.current_x + prev_sub_width;
        prev_sub_width += sub_tok_width;

        if sub.is_empty() {
            continue;
        }

        // A missing STYLEREFS/TextStyle is a hard NPE in Java; treat it as the
        // default style so malformed ALTO still parses.
        let style = font_id
            .and_then(|id| state.text_styles.get(id))
            .cloned()
            .unwrap_or_default();

        let mut token = LayoutToken::with_text(sub.clone(), state.current_page);
        // `FONTFAMILY` is empty for a few pdfalto styles (e.g. font23 in
        // sample3). Java then reports the family as "default".
        token.font = Some(match style.font_name.as_deref() {
            Some(family) if !family.trim().is_empty() => family.to_lowercase(),
            _ => "default".to_string(),
        });
        token.italic = style.italic;
        token.bold = style.bold;
        token.rotation = state.current_rotation;
        token.color_font = style.font_color.clone();
        token.subscript = style.subscript;
        token.superscript = style.superscript;
        token.x = sub_tok_x;
        token.y = state.current_y;
        token.width = sub_tok_width;
        token.height = state.current_height;
        token.font_size = style.font_size;

        let block = state.block.as_mut().unwrap();
        if block.font.is_none() {
            block.font = style.font_name.as_deref().map(|f| f.to_lowercase());
            if block.font.is_none() {
                token.font = Some("default".to_string());
            }
        }
        if state.nb_tokens == 0 {
            block.italic = style.italic;
            block.bold = style.bold;
        }
        if block.color_font.is_none() {
            block.color_font = style.font_color.clone();
        }

        state.nb_tokens += 1;
        state.add_token(token);
    }

    if let Some(last) = state.doc.tokenizations.last() {
        if !last.text.ends_with('-') {
            let token = LayoutToken::with_text(" ", state.current_page);
            state.add_token(token);
        }
    }
    let end = state.doc.tokenizations.len() as i32;
    if let Some(block) = state.block.as_mut() {
        block.end_token = end;
    }
}

fn utf16_len(s: &str) -> usize {
    // Java's String.length() counts UTF-16 code units.
    s.encode_utf16().count()
}

fn trim_and_normalise_text(content: &str) -> String {
    let trimmed = content.trim();
    normalise_text(trimmed).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<alto xmlns="http://www.loc.gov/standards/alto/ns-v2#">
  <Layout>
    <Page WIDTH="600" HEIGHT="800">
      <PrintSpace HPOS="0" VPOS="0" WIDTH="600" HEIGHT="800">
        <TextStyle ID="F1" FONTFAMILY="Times" FONTSIZE="10.0"/>
        <TextBlock HPOS="10" VPOS="10" WIDTH="100" HEIGHT="20">
          <TextLine HPOS="10" VPOS="10" WIDTH="100" HEIGHT="20">
            <String CONTENT="Hello" STYLEREFS="F1" HPOS="10" VPOS="10" WIDTH="50" HEIGHT="20"/>
            <String CONTENT="World" STYLEREFS="F1" HPOS="60" VPOS="10" WIDTH="50" HEIGHT="20"/>
          </TextLine>
        </TextBlock>
      </PrintSpace>
    </Page>
  </Layout>
</alto>"#;

    #[test]
    fn parses_blocks_and_tokens() {
        let doc = parse_alto(SAMPLE).expect("parse");
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.blocks.len(), 1);
        let texts: Vec<&str> = doc.blocks[0].tokens.iter().map(|t| t.text.as_str()).collect();
        assert!(texts.contains(&"Hello"));
        assert!(texts.contains(&"World"));
        // per String: the token plus a separator space; per TextLine and per
        // TextBlock: one newline. 2 + 2 + 2 = 6.
        assert_eq!(texts.last().copied(), Some("\n"));
        assert_eq!(texts.len(), 6);
        assert_eq!(doc.blocks[0].font.as_deref(), Some("times"));
    }

    #[test]
    fn coordinates_are_sticky_and_absolute() {
        let doc = parse_alto(SAMPLE).expect("parse");
        let hello = doc
            .blocks[0]
            .tokens
            .iter()
            .find(|t| t.text == "Hello")
            .unwrap();
        assert_eq!(hello.x, 10.0);
        assert_eq!(hello.y, 10.0);
        // the String is tokenized on its own, so it owns the full declared width
        assert_eq!(hello.width, 50.0);
        assert_eq!(hello.font_size, 10.0);
    }
}
