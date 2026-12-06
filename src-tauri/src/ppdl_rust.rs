//! Native Rust backend for PP-DocLayoutV4 (`ppdoclayout-cuda` crate).
//!
//! Two engines share the same GGUF weights and the same post-processing:
//! a CUDA one (NVRTC kernels + cuBLAS) and a pure-CPU one (AVX-512 kernels).
//! Startup picks CUDA when driver + device + NVRTC are all present and falls
//! back to CPU otherwise; there is no ONNX path any more.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ppdoclayout_cuda::cpu::CpuNet;
use ppdoclayout_cuda::post::{self, PostOut};
use ppdoclayout_cuda::Net;

use crate::ppdl_ffi::{PpdlV4Box, PpdlV4Output, PPDL_IMG_SIZE};

/// Activation arena: the graph peaks at ~944 MB of f32 at 800x800; 1.12 GB leaves headroom.
const ARENA_FLOATS: usize = 280_000_000;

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

    /// Same contract as [`crate::ppdl_ffi::PpdlBackend::infer_v4`]: /255 CHW
    /// 3x800x800 input, quads returned in original image pixel coordinates and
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
        let out: PostOut = post::run(
            &mut self.net,
            Path::new(""),
            ori_h as usize,
            ori_w as usize,
            threshold,
            false,
        )
        .map_err(|e| err("postprocess", e))?;
        let post_ms = t_post.elapsed().as_secs_f64() * 1000.0;

        Ok(PpdlV4Output {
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
        })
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
        let post_ms = t_post.elapsed().as_secs_f64() * 1000.0;

        Ok(PpdlV4Output {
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
        })
    }
}
