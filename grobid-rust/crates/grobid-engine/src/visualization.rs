//! `org.grobid.core.visualization` — SVG helpers used to inspect extraction.

use grobid_core::layout::{Block, Document};

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `BlockVisualizer.toSVG`: one `<rect>` per block, coloured by `color`.
pub fn blocks_to_svg(doc: &Document, color: &str, title: &str) -> String {
    let mut svg = String::new();
    svg.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    for page in &doc.pages {
        svg.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
            page.width, page.height, page.width, page.height
        ));
        svg.push_str(&format!(
            "<text x=\"10\" y=\"20\" font-size=\"12\">{}</text>\n",
            escape(title)
        ));
        for index in &page.blocks {
            let block: &Block = &doc.blocks[*index];
            if let Some(bounding_box) = &block.bounding_box {
                svg.push_str(&format!(
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1\"/>\n",
                    bounding_box.x,
                    bounding_box.y,
                    bounding_box.width,
                    bounding_box.height,
                    escape(color)
                ));
            }
        }
        svg.push_str("</svg>\n");
    }
    svg
}

/// `AnnotationUtil.toSVG`: highlight a list of tokens by their bounding box.
pub fn annotations_to_svg(doc: &Document, token_indices: &[usize], color: &str) -> String {
    let mut svg = String::new();
    svg.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    for page in &doc.pages {
        svg.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
            page.width, page.height, page.width, page.height
        ));
        for index in token_indices {
            if let Some(token) = doc.tokenizations.get(*index) {
                if token.page == page.number {
                    svg.push_str(&format!(
                        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" fill-opacity=\"0.4\"/>\n",
                        token.x, token.y, token.width, token.height, escape(color)
                    ));
                }
            }
        }
        svg.push_str("</svg>\n");
    }
    svg
}
