//! PP-DocLayoutV4 (ONNX) — quadrilateral layout detection with D²RO reading order.
//!
//! Mirrors PaddleX 3.8 `PPDocLayoutV4PostProcess` + `compute_reading_order`:
//! cubic 800x800 resize, /255 CHW input, 10-coord quads (center + 4 corner
//! offsets), flattened query×class top-300, DAG-based reading order.

use std::collections::HashMap;

use image::DynamicImage;
use ndarray::{arr2, Array4};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;

const S: usize = 800;
const NQ: usize = 300;

#[derive(Serialize, Clone)]
pub struct V4Box {
    pub cls_id: u32,
    pub score: f32,
    pub xmin: f32,
    pub ymin: f32,
    pub xmax: f32,
    pub ymax: f32,
    pub read_order: u32,
    pub quad: [[f32; 2]; 4],
}

pub struct V4Model {
    session: Session,
}

impl V4Model {
    pub fn load(path: &str) -> Result<Self, String> {
        let session = Session::builder()
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?
            .commit_from_file(path)
            .map_err(|e| e.to_string())?;
        Ok(Self { session })
    }

    pub fn infer(
        &mut self,
        image: &DynamicImage,
        threshold: f32,
        log_ctx: Option<(&str, u32)>,
    ) -> Result<Vec<V4Box>, String> {
        let t0 = std::time::Instant::now();
        let (w, h) = (image.width() as usize, image.height() as usize);
        let blob = preprocess(image);
        let mut input = Array4::<f32>::zeros((1, 3, S, S));
        for (i, v) in blob.into_iter().enumerate() {
            input[[0, i / (S * S), (i / S) % S, i % S]] = v;
        }
        let preprocess_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let im_shape = arr2(&[[S as f32, S as f32]]);
        let scale = arr2(&[[S as f32 / h as f32, S as f32 / w as f32]]);

        let outputs = self
            .session
            .run(ort::inputs![
                "image" => Tensor::from_array(input).map_err(|e| e.to_string())?,
                "im_shape" => Tensor::from_array(im_shape).map_err(|e| e.to_string())?,
                "scale_factor" => Tensor::from_array(scale).map_err(|e| e.to_string())?,
            ])
            .map_err(|e| e.to_string())?;
        let session_ms = t0.elapsed().as_secs_f64() * 1000.0 - preprocess_ms;

        let (det_shape, det) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if det_shape.len() != 2 || det_shape[1] != 10 {
            return Err(format!("unexpected V4 det shape: {:?}", det_shape));
        }
        let n = det_shape[0] as usize;
        let (_, qi_raw) = outputs[2]
            .try_extract_tensor::<i64>()
            .map_err(|e| e.to_string())?;
        let (_, rel) = outputs[3]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let (_, roor) = outputs[4]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if qi_raw.len() < n || rel.len() < NQ * NQ || roor.len() < NQ * NQ {
            return Err("V4 output tensors are shorter than expected".to_string());
        }

        let mut dets: Vec<RawDet> = Vec::new();
        for i in 0..n {
            let score = det[i * 10 + 1];
            let cls = det[i * 10] as i32;
            if cls < 0 || score <= threshold {
                continue;
            }
            let q = decode_quad(&det[i * 10 + 2..i * 10 + 10]);
            dets.push(RawDet {
                query: qi_raw[i] as usize,
                cls: cls as u32,
                score,
                quad: q,
                order: 0,
            });
        }

        // Unique queries in ascending order, like np.unique(qi).
        let mut uniq: Vec<usize> = dets.iter().map(|d| d.query).collect();
        uniq.sort_unstable();
        uniq.dedup();
        let mut pos_of = vec![usize::MAX; NQ];
        for (p, &q) in uniq.iter().enumerate() {
            if q < NQ {
                pos_of[q] = p;
            }
        }
        let m = uniq.len();
        let mut sub_rel = vec![0f32; m * m];
        let mut sub_roor = vec![0f32; m * m];
        for (a, &qa) in uniq.iter().enumerate() {
            for (b, &qb) in uniq.iter().enumerate() {
                sub_rel[a * m + b] = rel[qa * NQ + qb];
                sub_roor[a * m + b] = roor[qa * NQ + qb];
            }
        }
        let order = order_single_image(&sub_roor, &sub_rel, m);
        for d in &mut dets {
            d.order = order[pos_of[d.query]] as u32;
        }

        // Drop the page-sized "image" box (class 14), as PaddleX does.
        let page_area = (w * h) as f32;
        let area_thres = if w > h { 0.82 } else { 0.93 };
        if dets.len() > 1 {
            dets.retain(|d| {
                !(d.cls == 14 && quad_area(&d.quad) > area_thres * page_area)
            });
        }
        dedupe_overlaps(&mut dets);

        dets.sort_by_key(|d| d.order);
        let boxes = dets.into_iter().map(|d| d.into_v4_box()).collect();
        let post_ms = t0.elapsed().as_secs_f64() * 1000.0 - preprocess_ms - session_ms;

        let ctx = log_ctx
            .map(|(f, p)| {
                format!(
                    "{} p{}",
                    std::path::Path::new(f)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(f),
                    p
                )
            })
            .unwrap_or_else(|| "-".to_string());
        eprintln!(
            "[v4] {} backend=ORT-CPU img={}x{} thr={:.2} | preprocess {:.1} ms | session {:.1} ms | post {:.2} ms | total {:.1} ms | {}",
            ctx,
            w,
            h,
            threshold,
            preprocess_ms,
            session_ms,
            post_ms,
            t0.elapsed().as_secs_f64() * 1000.0,
            "v4",
        );
        Ok(boxes)
    }
}

impl RawDet {
    fn into_v4_box(self) -> V4Box {
        let xs = self.quad.iter().map(|p| p[0]);
        let ys = self.quad.iter().map(|p| p[1]);
        let xmin = xs.clone().fold(f32::INFINITY, f32::min);
        let xmax = xs.fold(f32::NEG_INFINITY, f32::max);
        let ymin = ys.clone().fold(f32::INFINITY, f32::min);
        let ymax = ys.fold(f32::NEG_INFINITY, f32::max);
        V4Box {
            cls_id: self.cls,
            score: self.score,
            xmin,
            ymin,
            xmax,
            ymax,
            read_order: self.order,
            quad: self.quad,
        }
    }
}

struct RawDet {
    query: usize,
    cls: u32,
    score: f32,
    quad: [[f32; 2]; 4],
    order: u32,
}

fn decode_quad(v: &[f32]) -> [[f32; 2]; 4] {
    // ONNX already emits absolute corners in original-image pixels:
    // [cls, score, x1, y1, x2, y2, x3, y3, x4, y4].
    [
        [v[0], v[1]],
        [v[2], v[3]],
        [v[4], v[5]],
        [v[6], v[7]],
    ]
}

fn quad_area(q: &[[f32; 2]; 4]) -> f32 {
    let mut a = 0f32;
    for i in 0..4 {
        let j = (i + 1) % 4;
        a += q[i][0] * q[j][1] - q[j][0] * q[i][1];
    }
    (a * 0.5).abs()
}

fn is_visual(cls: u32) -> bool {
    matches!(cls, 3 | 14 | 20 | 21) // chart, image, seal, table
}

/// Conservative duplicate removal: drop AABB IoU >= 0.8 pairs, keeping one
/// box per region unless both are visual blocks. PaddleX's stricter
/// `filter_boxes` is intentionally not used, so nested table cells and inline
/// formulas survive for xDoc.
fn dedupe_overlaps(dets: &mut Vec<RawDet>) {
    let n = dets.len();
    if n < 2 {
        return;
    }
    let mut dropped = vec![false; n];
    for i in 0..n {
        if dropped[i] {
            continue;
        }
        for j in (i + 1)..n {
            if dropped[j] {
                continue;
            }
            if is_visual(dets[i].cls) && is_visual(dets[j].cls) {
                continue;
            }
            let a = &dets[i];
            let b = &dets[j];
            let (axmin, axmax) = quad_bounds(&a.quad, 0);
            let (aymin, aymax) = quad_bounds(&a.quad, 1);
            let (bxmin, bxmax) = quad_bounds(&b.quad, 0);
            let (bymin, bymax) = quad_bounds(&b.quad, 1);
            let iw = (axmax.min(bxmax) - axmin.max(bxmin)).max(0.0);
            let ih = (aymax.min(bymax) - aymin.max(bymin)).max(0.0);
            let inter = iw * ih;
            let aa = (axmax - axmin) * (aymax - aymin);
            let bb = (bxmax - bxmin) * (bymax - bymin);
            let union = aa + bb - inter;
            if union > 0.0 && inter / union >= 0.8 {
                if a.score >= b.score {
                    dropped[j] = true;
                } else {
                    dropped[i] = true;
                    break;
                }
            }
        }
    }
    let mut idx = 0usize;
    dets.retain(|_| {
        let keep = !dropped[idx];
        idx += 1;
        keep
    });
}

fn quad_bounds(q: &[[f32; 2]; 4], axis: usize) -> (f32, f32) {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for p in q {
        lo = lo.min(p[axis]);
        hi = hi.max(p[axis]);
    }
    (lo, hi)
}

// ── Reading order (PaddleX compute_reading_order port) ─────────────────────

fn order_single_image(roor: &[f32], rel: &[f32], n: usize) -> Vec<i64> {
    if n <= 1 {
        return vec![0; n];
    }
    let mut edges: Vec<(usize, usize, f32)> = Vec::new();
    for i in 0..n {
        for j in 0..n {
            if i != j && roor[i * n + j] > 0.0 {
                edges.push((i, j, roor[i * n + j]));
            }
        }
    }
    let edges = remove_cycles(n, edges);
    let components = connected_components(n, &edges);

    let mut rel_scores = vec![0f32; n * n];
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let v = rel[i * n + j];
            let a = (-v.abs()).exp();
            rel_scores[i * n + j] = if v >= 0.0 { 1.0 / (1.0 + a) } else { a / (1.0 + a) };
        }
    }
    let mut node_votes = vec![0f32; n];
    for j in 0..n {
        let mut s = 0f32;
        for i in 0..n {
            s += rel_scores[i * n + j];
        }
        node_votes[j] = s;
    }

    let mut comp_sequences: Vec<Vec<usize>> = Vec::with_capacity(components.len());
    for comp in &components {
        if comp.len() == 1 {
            comp_sequences.push(comp.clone());
            continue;
        }
        let mut sorted_comp = comp.clone();
        sorted_comp.sort_unstable();
        let mut old2new = vec![usize::MAX; n];
        for (new, &old) in sorted_comp.iter().enumerate() {
            old2new[old] = new;
        }
        let m = sorted_comp.len();
        let mut mapped: Vec<(usize, usize)> = Vec::new();
        for &(u, v, _) in &edges {
            if u < n && v < n && old2new[u] != usize::MAX && old2new[v] != usize::MAX {
                mapped.push((old2new[u], old2new[v]));
            }
        }
        let mut local_rel = vec![0f32; m * m];
        for (a, &oa) in sorted_comp.iter().enumerate() {
            for (b, &ob) in sorted_comp.iter().enumerate() {
                local_rel[a * m + b] = rel_scores[oa * n + ob];
            }
        }
        let local_order = topo_sort(m, &mapped, &local_rel);
        comp_sequences.push(local_order.iter().map(|&i| sorted_comp[i]).collect());
    }

    let mut comp_avg: Vec<(f32, usize)> = components
        .iter()
        .enumerate()
        .map(|(ci, comp)| {
            let avg = comp.iter().map(|&node| node_votes[node]).sum::<f32>() / comp.len() as f32;
            (avg, ci)
        })
        .collect();
    comp_avg.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut order_list: Vec<usize> = Vec::with_capacity(n);
    for (_, ci) in comp_avg {
        order_list.extend_from_slice(&comp_sequences[ci]);
    }
    let mut pos = vec![0i64; n];
    for (rank, &node) in order_list.iter().enumerate() {
        pos[node] = rank as i64;
    }
    pos
}

fn topo_sort(n: usize, edges: &[(usize, usize)], rel_matrix: &[f32]) -> Vec<usize> {
    let mut in_degree = vec![0usize; n];
    let mut graph: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(i, j) in edges {
        graph[i].push(j);
        in_degree[j] += 1;
    }
    let mut candidates: Vec<usize> = (0..n).filter(|&i| in_degree[i] == 0).collect();
    let mut result = Vec::with_capacity(n);
    while !candidates.is_empty() {
        let best = if candidates.len() == 1 {
            candidates[0]
        } else {
            let mut best = candidates[0];
            let mut best_score = -1.0f32;
            for &c in &candidates {
                let mut score = 0f32;
                for &o in &candidates {
                    if o != c {
                        score += rel_matrix[c * n + o];
                    }
                }
                if score > best_score || (score == best_score && c < best) {
                    best_score = score;
                    best = c;
                }
            }
            best
        };
        candidates.retain(|&x| x != best);
        result.push(best);
        for &nb in &graph[best] {
            in_degree[nb] -= 1;
            if in_degree[nb] == 0 {
                candidates.push(nb);
            }
        }
    }
    result
}

fn find_cycle(n: usize, edges: &[(usize, usize, f32)]) -> Option<Vec<usize>> {
    let mut graph: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(i, j, _) in edges {
        graph[i].push(j);
    }
    let mut visited = vec![false; n];
    let mut rec_stack = vec![false; n];
    let mut path: Vec<usize> = Vec::new();
    for node in 0..n {
        if !visited[node] {
            if let Some(cycle) = dfs_cycle(node, &graph, &mut visited, &mut rec_stack, &mut path) {
                return Some(cycle);
            }
        }
    }
    None
}

fn dfs_cycle(
    u: usize,
    graph: &[Vec<usize>],
    visited: &mut [bool],
    rec_stack: &mut [bool],
    path: &mut Vec<usize>,
) -> Option<Vec<usize>> {
    visited[u] = true;
    rec_stack[u] = true;
    path.push(u);
    for &v in &graph[u] {
        if !visited[v] {
            if let Some(c) = dfs_cycle(v, graph, visited, rec_stack, path) {
                return Some(c);
            }
        } else if rec_stack[v] {
            let start = path.iter().position(|&x| x == v).unwrap_or(0);
            return Some(path[start..].to_vec());
        }
    }
    path.pop();
    rec_stack[u] = false;
    None
}

fn remove_cycles(n: usize, mut edges: Vec<(usize, usize, f32)>) -> Vec<(usize, usize, f32)> {
    while let Some(cycle) = find_cycle(n, &edges) {
        let mut min_edge: Option<(usize, usize)> = None;
        let mut min_conf = f32::INFINITY;
        for k in 0..cycle.len() {
            let i = cycle[k];
            let j = cycle[(k + 1) % cycle.len()];
            if let Some(&(_, _, w)) = edges.iter().find(|&&(a, b, _)| a == i && b == j) {
                if w < min_conf {
                    min_conf = w;
                    min_edge = Some((i, j));
                }
            }
        }
        let Some((i, j)) = min_edge else { break };
        if let Some(pos) = edges.iter().position(|&(a, b, _)| a == i && b == j) {
            edges.remove(pos);
        } else {
            break;
        }
    }
    edges
}

fn connected_components(n: usize, edges: &[(usize, usize, f32)]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut Vec<usize>, mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for &(i, j, _) in edges {
        let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
        if ri != rj {
            parent[ri] = rj;
        }
    }
    let mut idx_of_root: HashMap<usize, usize> = HashMap::new();
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        let idx = *idx_of_root.entry(r).or_insert_with(|| {
            comps.push(Vec::new());
            comps.len() - 1
        });
        comps[idx].push(i);
    }
    comps
}

// ── OpenCV-compatible cubic resize + tensor ────────────────────────────────

fn taps(n_src: usize, n_dst: usize) -> Vec<([usize; 4], [f32; 4])> {
    const A: f32 = -0.75;
    let scale = 1.0 / (n_dst as f64 / n_src as f64);
    (0..n_dst)
        .map(|d| {
            let f = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let s = f.floor();
            let x = f - s;
            let c0 = ((A * (x + 1.0) - 5.0 * A) * (x + 1.0) + 8.0 * A) * (x + 1.0) - 4.0 * A;
            let c1 = ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0;
            let c2 = ((A + 2.0) * (1.0 - x) - (A + 3.0)) * (1.0 - x) * (1.0 - x) + 1.0;
            let c3 = 1.0 - c0 - c1 - c2;
            let s = s as i64;
            let idx = [0i64, 1, 2, 3].map(|k| (s - 1 + k).clamp(0, n_src as i64 - 1) as usize);
            (idx, [c0, c1, c2, c3])
        })
        .collect()
}

fn resize_rgb(rgb: &[u8], h: usize, w: usize) -> Vec<u8> {
    let ty = taps(h, S);
    let tx = taps(w, S);
    let row = w * 3;
    let mut mid = vec![0f32; S * row];
    for (dy, (iy, b)) in ty.iter().enumerate() {
        let rows = iy.map(|y| &rgb[y * row..(y + 1) * row]);
        let out = &mut mid[dy * row..(dy + 1) * row];
        for (x, o) in out.iter_mut().enumerate() {
            let mut t = rows[0][x] as f32 * b[0];
            t = (rows[1][x] as f32).mul_add(b[1], t);
            t = (rows[2][x] as f32).mul_add(b[2], t);
            *o = (rows[3][x] as f32).mul_add(b[3], t);
        }
    }
    let mut out = vec![0u8; S * S * 3];
    for dy in 0..S {
        let src = &mid[dy * row..(dy + 1) * row];
        let dst = &mut out[dy * S * 3..(dy + 1) * S * 3];
        for (dx, (ix, a)) in tx.iter().enumerate() {
            for c in 0..3 {
                let mut t = src[ix[0] * 3 + c] * a[0];
                t = src[ix[1] * 3 + c].mul_add(a[1], t);
                t = src[ix[2] * 3 + c].mul_add(a[2], t);
                t = src[ix[3] * 3 + c].mul_add(a[3], t);
                dst[dx * 3 + c] = t.round_ties_even().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

fn to_tensor(rgb800: &[u8]) -> Vec<f32> {
    let k = (1.0f64 / 255.0) as f32;
    let mut x = vec![0f32; 3 * S * S];
    for (p, px) in rgb800.chunks_exact(3).enumerate() {
        for c in 0..3 {
            x[c * S * S + p] = px[c] as f32 * k;
        }
    }
    x
}

/// Model input tensor (NCHW, /255) for one page, for oracle tooling.
pub fn preprocess(image: &DynamicImage) -> Vec<f32> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let rgb = image.to_rgb8();
    let resized = resize_rgb(rgb.as_raw(), h, w);
    to_tensor(&resized)
}
