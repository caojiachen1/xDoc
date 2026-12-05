//! Rust implementation of the Wapiti linear-chain CRF runtime that GROBID uses
//! through `org.grobid.core.jni.WapitiModel`.
//!
//! The model file is the native Wapiti binary-ish text format:
//!
//! ```text
//! #mdl#<type>#<nact>
//! #rdr#<npats>/<ntoks>/<autouni>
//! <npats netstrings: pattern sources>
//! #qrk#<nlabels>
//! <nlabels netstrings: label names>
//! #qrk#<nobs>
//! <nobs netstrings: observation strings, first byte u|b|*>
//! <nact lines: flat_index=hexfloat>
//! ```
//!
//! A netstring is `<byte_len>:<bytes>,\n`. Flat weight indices follow Wapiti's
//! `mdl_sync` layout: a unigram observation owns `Y` consecutive slots, a bigram
//! observation owns `Y*Y` slots addressed as `yp*Y+y`.
//!
//! Patterns are expanded with the same semantics as Wapiti's `%x[offset,column]`:
//! out-of-sequence positions collapse to `_x-1`, `_x-2`, ... / `_x+1`, `_x+2`, ...
//! with `_x-#` / `_x+#` once the window is exhausted.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub struct CrfModel {
    pub labels: Vec<String>,
    patterns: Vec<Pattern>,
    obs: HashMap<Box<[u8]>, u32>,
    uni: Vec<Vec<(u8, f64)>>,
    bi: Vec<Vec<(u8, u8, f64)>>,
}

enum Item {
    Lit(Vec<u8>),
    Col { off: i32, col: usize },
}

struct Pattern {
    items: Vec<Item>,
}

impl CrfModel {
    pub fn load(path: &Path) -> Result<Self, String> {
        let data = fs::read(path).map_err(|e| format!("cannot read CRF model {}: {e}", path.display()))?;
        Self::from_bytes(&data)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        parse_model(data)
    }

    pub fn num_labels(&self) -> usize {
        self.labels.len()
    }

    /// Number of distinct observation strings in the model.
    pub fn num_observations(&self) -> usize {
        self.obs.len()
    }

    /// Viterbi decode over a feature matrix. `cols[t][c]` is the c-th feature
    /// column of token `t`. Returns one label index per token.
    pub fn decode(&self, cols: &[Vec<String>]) -> Vec<u8> {
        let y = self.labels.len();
        let len = cols.len();
        if len == 0 || y == 0 {
            return Vec::new();
        }

        let mut uni = vec![vec![0f64; y]; len];
        let mut bi: Vec<Vec<(u8, u8, f64)>> = vec![Vec::new(); len];

        for (t, _) in cols.iter().enumerate() {
            for pat in &self.patterns {
                let Some(obs) = expand(pat, cols, t) else {
                    continue;
                };
                let Some(&id) = self.obs.get(obs.as_slice()) else {
                    continue;
                };
                let id = id as usize;
                for &(l, w) in &self.uni[id] {
                    uni[t][l as usize] += w;
                }
                if t > 0 {
                    for &(yp, yy, w) in &self.bi[id] {
                        bi[t].push((yp, yy, w));
                    }
                }
            }
        }

        let mut score = vec![vec![f64::NEG_INFINITY; y]; len];
        let mut back = vec![vec![0u8; y]; len];
        score[0].copy_from_slice(&uni[0]);

        let mut trans = vec![0f64; y * y];
        for t in 1..len {
            trans.iter_mut().for_each(|v| *v = 0.0);
            for &(yp, yy, w) in &bi[t] {
                trans[yp as usize * y + yy as usize] += w;
            }
            for l in 0..y {
                let mut best = f64::NEG_INFINITY;
                let mut best_prev = 0u8;
                for p in 0..y {
                    let cand = score[t - 1][p] + trans[p * y + l];
                    if cand > best {
                        best = cand;
                        best_prev = p as u8;
                    }
                }
                score[t][l] = best + uni[t][l];
                back[t][l] = best_prev;
            }
        }

        let mut seq = vec![0u8; len];
        let mut arg = 0u8;
        let mut best = f64::NEG_INFINITY;
        for l in 0..y {
            if score[len - 1][l] > best {
                best = score[len - 1][l];
                arg = l as u8;
            }
        }
        seq[len - 1] = arg;
        for t in (0..len - 1).rev() {
            seq[t] = back[t + 1][seq[t + 1] as usize];
        }
        seq
    }

    /// `WapitiModel.label(String)` — takes the block of feature lines the parsers
    /// build, and returns one line per token with the predicted label appended.
    pub fn label(&self, features: &str) -> String {
        let mut out = String::new();
        let sequences: Vec<&str> = features
            .split("\n\n")
            .map(|block| block.trim_matches('\n'))
            .filter(|block| !block.trim().is_empty())
            .collect();
        for (sequence_index, sequence) in sequences.iter().enumerate() {
            let rows: Vec<Vec<String>> = sequence
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| line.split_whitespace().map(|f| f.to_string()).collect())
                .collect();
            if rows.is_empty() {
                continue;
            }
            if sequence_index > 0 && !out.is_empty() {
                out.push_str("\n\n");
            }
            let labels = self.decode(&rows);
            for (i, row) in rows.iter().enumerate() {
                out.push_str(&row.join("\t"));
                out.push('\t');
                out.push_str(&self.labels[labels[i] as usize]);
                out.push('\n');
            }
        }
        out.trim_matches('\n').to_string()
    }
}

struct Buf<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Buf<'a> {
    fn line(&mut self) -> &'a [u8] {
        let start = self.pos;
        while self.pos < self.data.len() && self.data[self.pos] != b'\n' {
            self.pos += 1;
        }
        let end = self.pos;
        if self.pos < self.data.len() {
            self.pos += 1;
        }
        &self.data[start..end]
    }

    fn netstring(&mut self) -> Result<&'a [u8], String> {
        let start = self.pos;
        while self.pos < self.data.len() && self.data[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == start || self.data.get(self.pos) != Some(&b':') {
            return Err("model error: netstring length".to_string());
        }
        let len: usize = std::str::from_utf8(&self.data[start..self.pos])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| "model error: netstring length parse".to_string())?;
        self.pos += 1;
        let s = self.pos;
        let e = s + len;
        if e > self.data.len() {
            return Err("model error: netstring out of bounds".to_string());
        }
        self.pos = e;
        if self.data.get(self.pos) == Some(&b',') {
            self.pos += 1;
        }
        if self.data.get(self.pos) == Some(&b'\n') {
            self.pos += 1;
        }
        Ok(&self.data[s..e])
    }
}

fn parse_model(data: &[u8]) -> Result<CrfModel, String> {
    let mut buf = Buf { data, pos: 0 };

    let head = String::from_utf8_lossy(buf.line()).to_string();
    let mut parts = head.split('#');
    if parts.next() != Some("") || parts.next() != Some("mdl") {
        return Err("model error: missing #mdl".to_string());
    }
    let _mtype: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "model error: model type".to_string())?;
    let nact: usize = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "model error: weight count".to_string())?;

    let rdr = String::from_utf8_lossy(buf.line()).to_string();
    let npats: usize = rdr
        .trim_start_matches("#rdr#")
        .split('/')
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "model error: #rdr".to_string())?;

    let mut patterns = Vec::with_capacity(npats);
    for _ in 0..npats {
        patterns.push(compile_pattern(buf.netstring()?));
    }

    let nlabels: usize = String::from_utf8_lossy(buf.line())
        .trim_start_matches("#qrk#")
        .parse()
        .map_err(|_| "model error: label count".to_string())?;
    let mut labels = Vec::with_capacity(nlabels);
    for _ in 0..nlabels {
        labels.push(String::from_utf8_lossy(buf.netstring()?).to_string());
    }

    let nobs: usize = String::from_utf8_lossy(buf.line())
        .trim_start_matches("#qrk#")
        .parse()
        .map_err(|_| "model error: observation count".to_string())?;
    let mut obs: HashMap<Box<[u8]>, u32> = HashMap::with_capacity(nobs);
    let mut kinds = Vec::with_capacity(nobs);
    for i in 0..nobs {
        let s = buf.netstring()?;
        kinds.push(match s.first() {
            Some(b'u') => 1u8,
            Some(b'b') => 2u8,
            Some(b'*') => 3u8,
            _ => 0u8,
        });
        obs.insert(s.to_vec().into_boxed_slice(), i as u32);
    }

    // Rebuild Wapiti's flat offsets, then bucket the sparse weights per observation.
    let y = nlabels as u64;
    let mut uni: Vec<Vec<(u8, f64)>> = vec![Vec::new(); nobs];
    let mut bi: Vec<Vec<(u8, u8, f64)>> = vec![Vec::new(); nobs];
    let mut offsets = Vec::with_capacity(nobs);
    let mut start = 0u64;
    for kind in &kinds {
        let mut uoff = u64::MAX;
        let mut boff = u64::MAX;
        if kind & 1 != 0 {
            uoff = start;
            start += y;
        }
        if kind & 2 != 0 {
            boff = start;
            start += y * y;
        }
        offsets.push((uoff, boff));
    }

    for _ in 0..nact {
        let line = buf.line();
        let s = std::str::from_utf8(line).map_err(|_| "model error: weight line not utf8".to_string())?;
        if s.trim().is_empty() {
            continue;
        }
        let (idx_s, w_s) = s
            .split_once('=')
            .ok_or_else(|| "model error: weight line".to_string())?;
        let idx: u64 = idx_s
            .parse()
            .map_err(|_| "model error: weight index".to_string())?;
        let w = parse_hex_float(w_s).ok_or_else(|| "model error: weight value".to_string())?;

        let o = offsets
            .binary_search_by(|&(uoff, boff)| {
                let (lo, hi) = if uoff != u64::MAX {
                    (uoff, uoff + y)
                } else {
                    (boff, boff + y * y)
                };
                if idx < lo {
                    std::cmp::Ordering::Greater
                } else if idx >= hi {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .map_err(|_| "model error: weight index outside every observation".to_string())?;
        let (uoff, boff) = offsets[o];
        if uoff != u64::MAX && idx >= uoff && idx < uoff + y {
            uni[o].push(((idx - uoff) as u8, w as f64));
        } else {
            let d = idx - boff;
            bi[o].push(((d / y) as u8, (d % y) as u8, w as f64));
        }
    }

    Ok(CrfModel {
        labels,
        patterns,
        obs,
        uni,
        bi,
    })
}

fn compile_pattern(src: &[u8]) -> Pattern {
    let mut items = Vec::new();
    let mut lit: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < src.len() {
        if src[i] == b'%' && i + 2 < src.len() && src[i + 1] == b'x' && src[i + 2] == b'[' {
            let mut j = i + 3;
            let off_start = j;
            while j < src.len() && src[j] != b',' {
                j += 1;
            }
            let off: i32 = std::str::from_utf8(&src[off_start..j])
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            j += 1;
            let col_start = j;
            while j < src.len() && src[j] != b']' {
                j += 1;
            }
            let col: usize = std::str::from_utf8(&src[col_start..j])
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            if !lit.is_empty() {
                items.push(Item::Lit(std::mem::take(&mut lit)));
            }
            items.push(Item::Col { off, col });
            i = j + 1;
        } else {
            lit.push(src[i]);
            i += 1;
        }
    }
    if !lit.is_empty() {
        items.push(Item::Lit(lit));
    }
    Pattern { items }
}

fn expand(pat: &Pattern, cols: &[Vec<String>], t: usize) -> Option<Vec<u8>> {
    const BEFORE: [&str; 5] = ["_x-1", "_x-2", "_x-3", "_x-4", "_x-#"];
    const AFTER: [&str; 5] = ["_x+1", "_x+2", "_x+3", "_x+4", "_x+#"];
    let mut out = Vec::with_capacity(32);
    for item in &pat.items {
        match item {
            Item::Lit(b) => out.extend_from_slice(b),
            Item::Col { off, col } => {
                let pos = t as i64 + *off as i64;
                if pos < 0 {
                    let k = ((-pos - 1) as usize).min(4);
                    out.extend_from_slice(BEFORE[k].as_bytes());
                } else if pos as usize >= cols.len() {
                    let k = (pos as usize - cols.len()).min(4);
                    out.extend_from_slice(AFTER[k].as_bytes());
                } else {
                    out.extend_from_slice(cols[pos as usize].get(*col)?.as_bytes());
                }
            }
        }
    }
    Some(out)
}

/// C99 hex float: `[-]0x<hex>[.<hex>]p[+-]<dec>`
fn parse_hex_float(s: &str) -> Option<f64> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    let (mant, exp) = s.split_once(['p', 'P'])?;
    let exp: i32 = exp.parse().ok()?;
    let (int_part, frac_part) = match mant.split_once('.') {
        Some((i, f)) => (i, f),
        None => (mant, ""),
    };
    let mut val = 0f64;
    for c in int_part.chars() {
        val = val * 16.0 + c.to_digit(16)? as f64;
    }
    let mut scale = 1.0 / 16.0;
    for c in frac_part.chars() {
        val += c.to_digit(16)? as f64 * scale;
        scale /= 16.0;
    }
    val *= 2f64.powi(exp);
    Some(if neg { -val } else { val })
}

#[cfg(test)]
mod tests {
    use super::parse_hex_float;

    #[test]
    fn hex_float() {
        assert!((parse_hex_float("0x1.0cfa7dc3b07ecp+0").unwrap() - 1.0506971934087188).abs() < 1e-12);
        assert!((parse_hex_float("0x1.ed0d5fc28acc2p-3").unwrap() - 0.2407481652493058).abs() < 1e-12);
        assert_eq!(parse_hex_float("0x0p+0"), Some(0.0));
        assert_eq!(parse_hex_float("garbage"), None);
    }
}
