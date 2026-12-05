//! Port of `org.grobid.core.layout.*` and the document model.
//!
//! Field names and defaults mirror the Java classes 1:1, because the CRF feature
//! vectors read these values directly. Any deviation here shows up as a feature
//! mismatch downstream, so keep this file boring and literal.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl BoundingBox {
    pub fn new(page: i32, x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            page,
            x,
            y,
            width,
            height,
        }
    }

    /// `BoundingBox.fromPointAndDimensions`
    pub fn from_point_and_dimensions(page: i32, x: f64, y: f64, width: f64, height: f64) -> Self {
        Self::new(page, x, y, width, height)
    }

    /// `BoundingBox.fromLayoutToken`
    pub fn from_layout_token(token: &LayoutToken) -> Self {
        Self::new(token.page, token.x, token.y, token.width, token.height)
    }

    pub fn x2(&self) -> f64 {
        self.x + self.width
    }

    pub fn y2(&self) -> f64 {
        self.y + self.height
    }

    /// `BoundingBox.boundBox`
    pub fn bound_box(&self, other: &BoundingBox) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let x2 = self.x2().max(other.x2());
        let y2 = self.y2().max(other.y2());
        Self::new(other.page, x, y, x2 - x, y2 - y)
    }

    /// `BoundingBox.contains`
    pub fn contains(&self, other: &BoundingBox) -> bool {
        let other_x2 = other.x + other.width;
        let other_y2 = other.y + other.height;
        self.x <= other.x && self.y <= other.y && self.x2() >= other_x2 && self.y2() >= other_y2
    }

    /// `BoundingBox.intersect`
    pub fn intersect(&self, other: &BoundingBox) -> bool {
        !(other.x > self.x2()
            || other.x2() < self.x
            || other.y > self.y2()
            || other.y2() < self.y)
    }

    /// `BoundingBox.distanceTo` — rectangle gap, zero when the boxes touch or
    /// overlap. This is not center distance: using centers makes a long table
    /// look disconnected from its own first cell.
    pub fn distance_to(&self, other: &BoundingBox) -> f64 {
        if self.page != other.page {
            return 1000.0 * (self.page - other.page).abs() as f64;
        }
        let left = self.x2() < other.x;
        let right = other.x2() < self.x;
        let bottom = other.y2() < self.y;
        let top = self.y2() < other.y;
        if top && left {
            dist(self.x2(), self.y2(), other.x, other.y)
        } else if left && bottom {
            dist(self.x2(), self.y, other.x, other.y2())
        } else if bottom && right {
            dist(self.x, self.y, other.x2(), other.y2())
        } else if right && top {
            dist(self.x, self.y2(), other.x2(), other.y)
        } else if left {
            other.x - self.x2()
        } else if right {
            self.x - other.x2()
        } else if bottom {
            self.y - other.y2()
        } else if top {
            other.y - self.y2()
        } else {
            0.0
        }
    }

    /// `BoundingBox.verticalDistanceTo`
    pub fn vertical_distance_to(&self, other: &BoundingBox) -> f64 {
        if other.y2() < self.y {
            self.y - other.y2()
        } else if self.y2() < other.y {
            other.y - self.y2()
        } else {
            0.0
        }
    }

    /// `BoundingBoxCalculator.calculateOneBox`
    pub fn calculate_one_box(tokens: &[LayoutToken]) -> Option<BoundingBox> {
        let mut b: Option<BoundingBox> = None;
        for token in tokens {
            // LayoutTokensUtil.noCoords
            if token.page == -1 || token.width <= 0.0 {
                continue;
            }
            let tb = BoundingBox::from_layout_token(token);
            b = Some(match b {
                None => tb,
                Some(current) => current.bound_box(&tb),
            });
        }
        b
    }
}

fn dist(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt()
}

/// `org.grobid.core.layout.LayoutToken`
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutToken {
    pub text: String,
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub font: Option<String>,
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    pub rotation: bool,
    /// Older GROBID kept a rotation flag on the token; some feature vectors read it.
    pub subscript: bool,
    pub superscript: bool,
    pub color_font: Option<String>,
    pub offset: i32,
    pub block_ptr: i32,
    pub new_line_after: bool,
}

impl LayoutToken {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            // Synthetic tokens (separators, newlines) carry no geometry. Java
            // reports x/y = -1 and w/h = 0 for them, which the oracle diff checks.
            x: -1.0,
            y: -1.0,
            block_ptr: -1,
            ..Default::default()
        }
    }

    pub fn with_text(text: impl Into<String>, page: i32) -> Self {
        Self {
            text: text.into(),
            page,
            x: -1.0,
            y: -1.0,
            block_ptr: -1,
            ..Default::default()
        }
    }

    /// `LayoutToken.t()`
    pub fn t(&self) -> &str {
        &self.text
    }

    pub fn is_bold(&self) -> bool {
        self.bold
    }

    pub fn is_superscript(&self) -> bool {
        self.superscript
    }

    pub fn is_italic(&self) -> bool {
        self.italic
    }
}

/// `org.grobid.core.layout.Block`
#[derive(Clone, Debug, Default)]
pub struct Block {
    pub tokens: Vec<LayoutToken>,
    pub bounding_box: Option<BoundingBox>,
    pub font: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub color_font: Option<String>,
    pub font_size: f64,
    pub start_token: i32,
    pub end_token: i32,
    pub page: i32,
}

impl Block {
    pub fn new() -> Self {
        Self {
            start_token: -1,
            end_token: -1,
            ..Default::default()
        }
    }

    pub fn add_token(&mut self, token: LayoutToken) {
        self.tokens.push(token);
    }

    /// `Block.getText()`: the concatenation of every token text.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for token in &self.tokens {
            out.push_str(&token.text);
        }
        out
    }

    pub fn nb_tokens(&self) -> usize {
        self.tokens.len()
    }

    /// `Block.isNull()` — an empty block carries neither tokens nor text.
    pub fn is_null(&self) -> bool {
        self.tokens.is_empty()
    }

    pub fn x(&self) -> f64 {
        self.bounding_box.as_ref().map(|b| b.x).unwrap_or(0.0)
    }

    pub fn y(&self) -> f64 {
        self.bounding_box.as_ref().map(|b| b.y).unwrap_or(0.0)
    }

    pub fn width(&self) -> f64 {
        self.bounding_box.as_ref().map(|b| b.width).unwrap_or(0.0)
    }

    pub fn height(&self) -> f64 {
        self.bounding_box.as_ref().map(|b| b.height).unwrap_or(0.0)
    }
}

/// `org.grobid.core.layout.Page`
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub number: i32,
    pub width: f64,
    pub height: f64,
    /// Indices into `Document::blocks`.
    pub blocks: Vec<usize>,
    /// `Page.mainArea`, computed from the block coordinates, not from ALTO's PrintSpace.
    pub main_area: Option<BoundingBox>,
    /// Number of characters on the page, filled by `produce_statistics`.
    pub page_length_char: i32,
}

impl Page {
    pub fn new(number: i32) -> Self {
        Self {
            number,
            ..Default::default()
        }
    }

    /// `Page.isEven`
    pub fn is_even(&self) -> bool {
        self.number % 2 == 0
    }
}

/// `org.grobid.core.document.DocumentPointer`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocumentPointer {
    pub block_ptr: usize,
    /// Token position relative to the start of the block.
    pub token_doc_pos: usize,
}

impl DocumentPointer {
    pub fn new(block_ptr: usize, token_doc_pos: usize) -> Self {
        Self {
            block_ptr,
            token_doc_pos,
        }
    }
}

/// `org.grobid.core.document.DocumentPiece`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocumentPiece {
    pub left: DocumentPointer,
    pub right: DocumentPointer,
}

impl DocumentPiece {
    pub fn new(left: DocumentPointer, right: DocumentPointer) -> Self {
        Self { left, right }
    }
}

/// `org.grobid.core.document.Document`
#[derive(Clone, Debug, Default)]
pub struct Document {
    pub pages: Vec<Page>,
    pub blocks: Vec<Block>,
    /// Global tokenization, in reading order, newlines included.
    pub tokenizations: Vec<LayoutToken>,
    pub language: Option<String>,
    pub min_character_density: f64,
    pub max_character_density: f64,
    pub min_block_spacing: f64,
    pub max_block_spacing: f64,
    /// Java starts this at -1, so the value is one less than the token count.
    pub document_length_char: i32,
}

impl Document {
    pub fn new() -> Self {
        Self {
            document_length_char: -1,
            ..Default::default()
        }
    }

    /// `LayoutTokensUtil.toText` — concatenate token texts without separators.
    pub fn tokens_to_text(tokens: &[LayoutToken]) -> String {
        tokens.iter().map(|t| t.text.as_str()).collect()
    }

    /// `LayoutTokensUtil.normalizeText` — newlines to spaces, collapse runs.
    pub fn normalize_tokens_text(tokens: &[LayoutToken]) -> String {
        crate::unicode::normalize_space(&Self::tokens_to_text(tokens).replace('\n', " "))
    }

    pub fn add_block(&mut self, block: Block) -> usize {
        self.blocks.push(block);
        self.blocks.len() - 1
    }

    pub fn add_page(&mut self, page: Page) {
        self.pages.push(page);
    }

    /// `Document.produceStatistics`
    pub fn produce_statistics(&mut self) {
        for block in &self.blocks {
            self.document_length_char += block.tokens.len() as i32;
        }

        self.max_block_spacing = 0.0;
        self.min_block_spacing = 10000.0;
        let mut previous_block_bottom = 0.0f64;
        for page_index in 0..self.pages.len() {
            let page_height = self.pages[page_index].height;
            let block_indices = self.pages[page_index].blocks.clone();
            let mut page_length = 0;
            for (block_index, &bi) in block_indices.iter().enumerate() {
                let block = &self.blocks[bi];
                if block_index != 0 && previous_block_bottom > 0.0 {
                    let spacing = block.y() - previous_block_bottom;
                    if spacing > 0.0 && spacing < page_height {
                        if spacing > self.max_block_spacing {
                            self.max_block_spacing = spacing;
                        } else if spacing < self.min_block_spacing {
                            self.min_block_spacing = spacing;
                        }
                    }
                }
                previous_block_bottom = block.y() + block.height();
                page_length += block.tokens.len() as i32;
            }
            self.pages[page_index].page_length_char = page_length;
        }

        self.max_character_density = 0.0;
        self.min_character_density = 1000000.0;
        for block in &self.blocks {
            if block.height() == 0.0 || block.width() == 0.0 {
                continue;
            }
            let text = block.text();
            if !text.contains("@PAGE") && !text.contains("@IMAGE") {
                let surface = block.width() * block.height();
                let density = text.len() as f64 / surface;
                if density < self.min_character_density {
                    self.min_character_density = density;
                }
                if density > self.max_character_density {
                    self.max_character_density = density;
                }
            }
        }
    }

    /// `Document.calculatePageMainAreas`
    pub fn calculate_page_main_areas(&mut self) {
        let mut left_even: Vec<i32> = Vec::new();
        let mut right_even: Vec<i32> = Vec::new();
        let mut left_odd: Vec<i32> = Vec::new();
        let mut right_odd: Vec<i32> = Vec::new();
        let mut top: Vec<i32> = Vec::new();
        let mut bottom: Vec<i32> = Vec::new();

        for block in &mut self.blocks {
            if let Some(b) = BoundingBox::calculate_one_box(&block.tokens) {
                block.bounding_box = Some(b);
            }
            if block.x() == 0.0
                || block.height() < 20.0
                || block.width() < 20.0
                || block.height() * block.width() < 3000.0
            {
                continue;
            }
            if block.page % 2 == 0 {
                left_even.push(block.x() as i32);
                right_even.push((block.x() + block.width()) as i32);
            } else {
                left_odd.push(block.x() as i32);
                right_odd.push((block.x() + block.width()) as i32);
            }
            top.push(block.y() as i32);
            bottom.push((block.y() + block.height()) as i32);
        }

        let page_size = self.pages.len();
        if !left_even.is_empty() && !left_odd.is_empty() {
            let mut page_even_x = 0;
            let mut page_even_width = 0;
            if page_size > 1 {
                page_even_x = coord_item(&left_even, true);
                page_even_width = coord_item(&right_even, false) - page_even_x + 1;
            }
            let page_odd_x = coord_item(&left_odd, true);
            let page_odd_width = coord_item(&right_odd, false) - page_odd_x + 1;
            let page_y = coord_item(&top, true);
            let page_height = coord_item(&bottom, false) - page_y + 1;
            for page in &mut self.pages {
                let (x, width) = if page.is_even() {
                    (page_even_x, page_even_width)
                } else {
                    (page_odd_x, page_odd_width)
                };
                page.main_area = Some(BoundingBox::from_point_and_dimensions(
                    page.number,
                    x as f64,
                    page_y as f64,
                    width as f64,
                    page_height as f64,
                ));
            }
        } else {
            for page in &mut self.pages {
                let (width, height) = (page.width, page.height);
                page.main_area = Some(BoundingBox::from_point_and_dimensions(
                    page.number,
                    0.0,
                    0.0,
                    width,
                    height,
                ));
            }
        }
    }
}

/// `Document.getCoordItem` — the count-based early exit is dead code in Java too.
fn coord_item(values: &[i32], get_min: bool) -> i32 {
    let mut res = values[0];
    for &value in values {
        if get_min {
            if value < res {
                res = value;
            }
        } else if value > res {
            res = value;
        }
    }
    res
}
