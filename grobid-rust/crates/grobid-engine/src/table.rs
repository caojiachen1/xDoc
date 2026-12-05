//! Port of `org.grobid.core.data.table`: line/cell reconstruction used by
//! `Table.processTableContent`. It is deliberately coordinate-driven because
//! the CRF only gives us the table caption, not row/column structure.

use grobid_core::layout::LayoutToken;

const DEFAULT: f64 = -1.0;

#[derive(Clone, Debug)]
struct LinePart {
    tokens: Vec<LayoutToken>,
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl LinePart {
    fn new() -> Self {
        Self {
            tokens: Vec::new(),
            top: DEFAULT,
            bottom: DEFAULT,
            left: DEFAULT,
            right: DEFAULT,
        }
    }

    fn add(&mut self, token: LayoutToken) {
        let y = token.y;
        let height = token.height;
        if y != DEFAULT {
            if self.top == DEFAULT || y < self.top {
                self.top = y;
            }
            if height != DEFAULT {
                let bottom = y + height;
                if self.bottom == DEFAULT || bottom > self.bottom {
                    self.bottom = bottom;
                }
            }
        }
        let x = token.x;
        let width = token.width;
        if x != DEFAULT {
            if self.left == DEFAULT || x < self.left {
                self.left = x;
            }
            if width != DEFAULT {
                let right = x + width;
                if self.right == DEFAULT || right > self.right {
                    self.right = right;
                }
            }
        }
        self.tokens.push(token);
    }

    fn text(&self) -> String {
        self.tokens.iter().map(|token| token.text.as_str()).collect()
    }
}

#[derive(Clone, Debug)]
struct Line {
    parts: Vec<LinePart>,
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl Line {
    fn new() -> Self {
        Self {
            parts: Vec::new(),
            top: DEFAULT,
            bottom: DEFAULT,
            left: DEFAULT,
            right: DEFAULT,
        }
    }

    fn add_part(&mut self, part: LinePart) {
        if self.top == DEFAULT || part.top < self.top {
            self.top = part.top;
        }
        if self.bottom == DEFAULT || part.bottom > self.bottom {
            self.bottom = part.bottom;
        }
        if self.left == DEFAULT || part.left < self.left {
            self.left = part.left;
        }
        if self.right == DEFAULT || part.right > self.right {
            self.right = part.right;
        }
        self.parts.push(part);
    }

    fn intersects_vertically(&self, part: &LinePart) -> bool {
        if self.parts.is_empty() {
            return true;
        }
        !(self.top > part.bottom || self.bottom < part.top)
    }

    fn text(&self) -> String {
        self.parts.iter().map(LinePart::text).collect()
    }
}

#[derive(Clone, Debug)]
struct Cell {
    line: Line,
    position_row: i32,
    position_column: i32,
    colspan: i32,
    merged: bool,
}

impl Cell {
    fn new() -> Self {
        Self {
            line: Line::new(),
            position_row: -1,
            position_column: -1,
            colspan: 1,
            merged: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.line.parts.is_empty()
    }

    fn intersects_horizontally(&self, part: &LinePart) -> bool {
        if self.line.parts.is_empty() {
            return true;
        }
        !(self.line.left > part.right || self.line.right < part.left)
    }
}

#[derive(Clone, Debug)]
struct Row {
    cells: Vec<Cell>,
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl Row {
    fn new() -> Self {
        Self {
            cells: Vec::new(),
            top: DEFAULT,
            bottom: DEFAULT,
            left: DEFAULT,
            right: DEFAULT,
        }
    }

    fn add_cell(&mut self, cell: Cell) {
        if self.top == DEFAULT || cell.line.top < self.top {
            self.top = cell.line.top;
        }
        if self.bottom == DEFAULT || cell.line.bottom > self.bottom {
            self.bottom = cell.line.bottom;
        }
        if self.left == DEFAULT || cell.line.left < self.left {
            self.left = cell.line.left;
        }
        if self.right == DEFAULT || cell.line.right > self.right {
            self.right = cell.line.right;
        }
        self.cells.push(cell);
    }
}

fn extract_line_parts(tokens: &[LayoutToken]) -> Vec<LinePart> {
    let mut parts: Vec<LinePart> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if index == 0 {
            parts.push(LinePart::new());
        }
        if token.text != "\n" {
            if let Some(part) = parts.last_mut() {
                part.add(token.clone());
            }
        } else {
            parts.push(LinePart::new());
        }
    }
    parts
}

/// `Line.extractLines`: bottom-up chaining of line parts whose vertical
/// extents overlap, then sort top-to-bottom.
fn extract_lines(mut parts: Vec<LinePart>) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut current: Option<usize> = None;
    let mut index = parts.len() as isize - 1;
    while !parts.is_empty() && index >= 0 {
        if parts[index as usize].text().is_empty() {
            parts.remove(index as usize);
            index -= 1;
            continue;
        }
        let part = parts[index as usize].clone();
        match current {
            None => {
                let mut line = Line::new();
                line.add_part(part);
                lines.push(line);
                current = Some(lines.len() - 1);
                parts.remove(index as usize);
                index -= 1;
            }
            Some(line_index) => {
                if lines[line_index].intersects_vertically(&part) {
                    lines[line_index].add_part(part);
                    parts.remove(index as usize);
                    index = parts.len() as isize - 1;
                } else if index == 0 {
                    current = None;
                    index = parts.len() as isize - 1;
                } else {
                    index -= 1;
                }
            }
        }
    }
    lines.sort_by(|left, right| {
        left.top
            .partial_cmp(&right.top)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lines
}

fn extract_rows(lines: &[Line]) -> Vec<Row> {
    let mut rows = Vec::new();
    for line in lines {
        if line.text().is_empty() {
            continue;
        }
        let mut parts = line.parts.clone();
        let mut row = Row::new();
        let mut current: Option<usize> = None;
        let mut index = parts.len() as isize - 1;
        while !parts.is_empty() && index >= 0 {
            let part = parts[index as usize].clone();
            match current {
                None => {
                    let mut cell = Cell::new();
                    cell.line.add_part(part);
                    row.add_cell(cell);
                    current = Some(row.cells.len() - 1);
                    parts.remove(index as usize);
                    index -= 1;
                }
                Some(cell_index) => {
                    if row.cells[cell_index].intersects_horizontally(&part) {
                        row.cells[cell_index].line.add_part(part);
                        parts.remove(index as usize);
                        index = parts.len() as isize - 1;
                    } else if index == 0 {
                        current = None;
                        index = parts.len() as isize - 1;
                    } else {
                        index -= 1;
                    }
                }
            }
        }
        row.cells.sort_by(|left, right| {
            left.line
                .left
                .partial_cmp(&right.line.left)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        rows.push(row);
    }
    rows
}

fn column_count(rows: &[Row]) -> usize {
    rows.iter().map(|row| row.cells.len()).max().unwrap_or(0)
}

/// `Row.insertEmptyCells`, preserving Java's mutation order (and its quirks).
fn insert_empty_cells(rows: &mut [Row], columns: usize) {
    for column in 0..columns {
        let mut current_left_most = DEFAULT;
        let mut next_column_left_most = DEFAULT;

        for row in rows.iter() {
            if column > row.cells.len().saturating_sub(1) {
                continue;
            }
            let cell = &row.cells[column];
            if current_left_most == DEFAULT || current_left_most > cell.line.left {
                current_left_most = cell.line.left;
            }
            if column + 1 < row.cells.len() {
                let next = &row.cells[column + 1];
                if next_column_left_most == DEFAULT || next_column_left_most > next.line.left {
                    next_column_left_most = next.line.left;
                }
            }
        }

        let mut current_right_most = DEFAULT;
        for row in rows.iter() {
            if column > row.cells.len().saturating_sub(1) {
                continue;
            }
            let cell = &row.cells[column];
            if next_column_left_most != DEFAULT
                && cell.line.right < next_column_left_most
                && (current_right_most == DEFAULT || current_right_most < cell.line.right)
            {
                current_right_most = cell.line.right;
            }
        }

        for row_index in 0..rows.len() {
            let cell_count = rows[row_index].cells.len();
            if column > cell_count.saturating_sub(1) {
                let mut cell = Cell::new();
                cell.line.left = current_left_most;
                cell.line.right = current_right_most;
                cell.position_row = row_index as i32;
                cell.position_column = column as i32;
                rows[row_index].add_cell(cell);
                continue;
            }

            let cell = rows[row_index].cells[column].clone();
            if cell.line.right <= current_right_most || current_right_most == DEFAULT {
                rows[row_index].cells[column].position_row = row_index as i32;
                rows[row_index].cells[column].position_column = column as i32;
            } else if cell.line.left > current_right_most {
                let mut new_cell = Cell::new();
                new_cell.line.right = cell.line.right;
                new_cell.line.left = current_left_most;
                new_cell.position_row = row_index as i32;
                new_cell.position_column = column as i32;
                rows[row_index].cells.insert(column, new_cell);
            } else {
                let mut new_cell = Cell::new();
                new_cell.line.right = cell.line.right;
                new_cell.line.left = next_column_left_most;
                new_cell.position_row = row_index as i32;
                new_cell.position_column = column as i32 + 1;
                new_cell.merged = true;
                rows[row_index].cells.insert(column + 1, new_cell);

                let mut z = column as isize;
                while z >= 0 {
                    let colspan_cell = &mut rows[row_index].cells[z as usize];
                    if !colspan_cell.is_empty() {
                        colspan_cell.colspan += 1;
                        if colspan_cell.position_row == -1 {
                            colspan_cell.position_row = z as i32;
                        }
                        if colspan_cell.position_column == -1 {
                            colspan_cell.position_column = column as i32;
                        }
                        break;
                    }
                    z -= 1;
                }
            }
        }
    }

    for row in rows.iter_mut() {
        row.cells.retain(|cell| !cell.merged);
    }
}

/// Serialize the table body exactly as `Table.processTableContent` does.
pub fn to_tei_rows(tokens: &[LayoutToken]) -> String {
    let line_parts = extract_line_parts(tokens);
    let lines = extract_lines(line_parts);
    let mut rows = extract_rows(&lines);
    let columns = column_count(&rows);
    if std::env::var_os("GROBID_TRACE_TABLE").is_some() {
        eprintln!(
            "TABLE tokens={} newlines={} lines={} rows={} columns={}",
            tokens.len(),
            tokens.iter().filter(|token| token.text == "\n").count(),
            lines.len(),
            rows.len(),
            columns
        );
        for token in tokens.iter().take(20) {
            eprintln!("  {:?} y={} x={}", token.text, token.y, token.x);
        }
    }
    insert_empty_cells(&mut rows, columns);

    let mut out = String::from("<table>");
    for row in &rows {
        out.push_str("<row>");
        for cell in &row.cells {
            out.push_str("<cell");
            if cell.colspan > 1 {
                out.push_str(&format!(" cols=\"{}\"", cell.colspan));
            }
            out.push('>');
            out.push_str(&crate::tei::xml_text(cell.line.text().trim()));
            out.push_str("</cell>");
        }
        out.push_str("</row>");
    }
    out.push_str("</table>");
    out
}
