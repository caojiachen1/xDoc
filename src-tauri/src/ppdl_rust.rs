//! Native Rust backend for PP-DocLayout (`ppdoclayout-cuda` crate).
//!
//! The engine runs both checkpoint revisions: V4 (quads, deformation head,
//! D²RO ordering) and V3 (axis-aligned boxes, mask-derived reference boxes,
//! vote-based ordering), detected from the weight names at load time.
//!
//! Two executors share the same weights and the same post-processing: a CUDA
//! one (NVRTC kernels + cuBLAS) and a pure-CPU one (AVX-512 kernels). Startup
//! picks CUDA when driver + device + NVRTC are all present and falls back to CPU
//! otherwise; there is no ONNX path any more.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ppdoclayout_cuda::cpu::CpuNet;
use ppdoclayout_cuda::post::{self, PostOut};
use ppdoclayout_cuda::Net;

use crate::ppdl_ffi::{PpdlV4Box, PpdlV4Output, PPDL_IMG_SIZE};

/// Activation arena: the V4 graph peaks at ~944 MB of f32 at 800x800 and V3 at
/// ~1.05 GB (the mask head keeps 200x200x32 plus two 400x400 attention tensors);
/// 1.28 GB leaves headroom for both.
const ARENA_FLOATS: usize = 320_000_000;

/// Set from the settings UI; `XDOC_PPDL_BACKEND=rust` also turns it on.
static WANT_RUST: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    WANT_RUST.store(on, Ordering::SeqCst);
}

/// Whether the next V4 load should instantiate the native backend.
pub fn wanted() -> bool {
    WANT_RUST.load(Ordering::Relaxed)
        || std::env::var("XDOC_PPDL_BACKEND")
            .map(|v| v.eq_ignore_ascii_case("rust"))
            .unwrap_or(false)
}

fn err<E: std::fmt::Display>(what: &str, e: E) -> String {
    format!("rust ppdl {what} failed: {e}")
}

pub struct RustPpdl {
    net: Net,
    captured: bool,
}

// `Net` holds raw CUDA handles (graph/exec) that the compiler treats as
// non-Send. Access is serialised by the `tokio::sync::Mutex` in `ModelState`
// and the context stays current on the thread that launches the work, so
// moving the handle between threads is safe.
unsafe impl Send for RustPpdl {}

impl RustPpdl {
    pub fn load_and_init(model_path: &Path) -> Result<Self, String> {
        let net = Net::new(model_path, ARENA_FLOATS).map_err(|e| err("init", e))?;
        Ok(Self { net, captured: false })
    }

    /// Checkpoint revision the loaded weights belong to (3 or 4).
    pub fn version(&self) -> i32 {
        self.net.version
    }

    /// Same contract as [`crate::ppdl_ffi::PpdlBackend::infer_v4`]: /255 CHW
    /// 3x800x800 input, boxes returned in original image pixel coordinates and
    /// already sorted by reading order.
    pub fn infer_v4(
        &mut self,
        image_chw: &[f32],
        ori_h: i32,
        ori_w: i32,
        threshold: f32,
    ) -> Result<PpdlV4Output, String> {
        if image_chw.len() != 3 * PPDL_IMG_SIZE * PPDL_IMG_SIZE {
            return Err(format!(
                "input must be 3x{PPDL_IMG_SIZE}x{PPDL_IMG_SIZE} f32, got {}",
                image_chw.len()
            ));
        }
        // The backend is created on a spawn_blocking thread and used from
        // whichever worker picks up the next page, so re-bind the CUDA
        // primary context to the calling thread first.
        self.net.eng.ctx.bind_to_thread().map_err(|e| err("ctx", e))?;

        let t_graph = Instant::now();
        if !self.captured {
            // First call pays kernel compilation + graph capture.
            self.net.capture_graph(image_chw).map_err(|e| err("capture", e))?;
            self.captured = true;
        } else {
            self.net.set_input(image_chw).map_err(|e| err("upload", e))?;
            self.net.replay().map_err(|e| err("replay", e))?;
        }
        self.net.eng.sync().map_err(|e| err("sync", e))?;
        let graph_ms = t_graph.elapsed().as_secs_f64() * 1000.0;

        let t_post = Instant::now();
        let out = if self.net.version == 3 {
            let dets = post::run_v3(&mut self.net, ori_h as usize, ori_w as usize)
                .map_err(|e| err("postprocess", e))?;
            v3_output(dets, threshold, graph_ms, t_post)
        } else {
            let out: PostOut = post::run(
                &mut self.net,
                Path::new(""),
                ori_h as usize,
                ori_w as usize,
                threshold,
                false,
            )
            .map_err(|e| err("postprocess", e))?;
            v4_output(out, graph_ms, t_post)
        };
        Ok(out)
    }
}

/// Pure-CPU engine: same graph, same weights, AVX-512 kernels.
pub struct RustPpdlCpu {
    net: CpuNet,
}

impl RustPpdlCpu {
    pub fn load_and_init(model_path: &Path) -> Result<Self, String> {
        let net = CpuNet::load(model_path).map_err(|e| err("cpu init", e))?;
        Ok(Self { net })
    }

    /// Checkpoint revision the loaded weights belong to (3 or 4).
    pub fn version(&self) -> i32 {
        self.net.version
    }

    /// Same contract as [`RustPpdl::infer_v4`].
    pub fn infer_v4(
        &mut self,
        image_chw: &[f32],
        ori_h: i32,
        ori_w: i32,
        threshold: f32,
    ) -> Result<PpdlV4Output, String> {
        if image_chw.len() != 3 * PPDL_IMG_SIZE * PPDL_IMG_SIZE {
            return Err(format!(
                "input must be 3x{PPDL_IMG_SIZE}x{PPDL_IMG_SIZE} f32, got {}",
                image_chw.len()
            ));
        }
        let t_graph = Instant::now();
        let o = self.net.forward(image_chw).map_err(|e| err("forward", e))?;
        let graph_ms = t_graph.elapsed().as_secs_f64() * 1000.0;

        let t_post = Instant::now();
        let out = if self.net.version == 3 {
            let dets = post::run_v3_data(&o.logits, &o.boxes, &o.rel, ori_h as usize, ori_w as usize);
            v3_output(dets, threshold, graph_ms, t_post)
        } else {
            let out: PostOut = post::run_data(
                &o.logits,
                &o.boxes,
                &o.rel,
                &o.roor,
                &o.warp,
                &self.net.warp_centers,
                Path::new(""),
                ori_h as usize,
                ori_w as usize,
                threshold,
                false,
            )
            .map_err(|e| err("postprocess", e))?;
            v4_output(out, graph_ms, t_post)
        };
        Ok(out)
    }
}

fn v4_output(out: PostOut, graph_ms: f64, t_post: Instant) -> PpdlV4Output {
    let post_ms = t_post.elapsed().as_secs_f64() * 1000.0;
    PpdlV4Output {
        boxes: out
            .dets
            .into_iter()
            .map(|d| PpdlV4Box {
                cls_id: d.cls_id,
                score: d.score,
                quad: d.quad,
                read_order: d.order,
            })
            .collect(),
        warp: out.warp,
        infer_ms: graph_ms + post_ms,
        graph_ms,
    }
}

/// V3 predicts rectangles, so each detection is lifted to its four corners; the
/// downstream layout code only ever reads the corner bounds. V3 has no per-image
/// warp, so that field stays at zero. The reference decoder emits all 300 rows
/// unfiltered, so the score cut happens here to match the GGML path.
fn v3_output(dets: Vec<post::V3Det>, threshold: f32, graph_ms: f64, t_post: Instant) -> PpdlV4Output {
    let post_ms = t_post.elapsed().as_secs_f64() * 1000.0;
    PpdlV4Output {
        boxes: dets
            .into_iter()
            .filter(|d| d.score > threshold)
            .map(|d| PpdlV4Box {
                cls_id: d.cls_id,
                score: d.score,
                quad: [
                    [d.x0, d.y0],
                    [d.x1, d.y0],
                    [d.x1, d.y1],
                    [d.x0, d.y1],
                ],
                read_order: d.order,
            })
            .collect(),
        warp: [0.0; 5],
        infer_ms: graph_ms + post_ms,
        graph_ms,
    }
}
