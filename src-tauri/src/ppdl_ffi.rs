//! Dynamic loader for `ppdoclayout_c.dll` — the PP-DocLayoutV3/V4 ggml backend
//! (github.com/caojiachen1/ppdoclayout-ggml). The DLL and its `ggml*.dll`
//! dependencies live in a dedicated `ppdl/` directory so they never collide
//! with the llama.cpp `ggml*.dll` versions used by the OCR engine.

use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};

use libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH;
use libloading::{Library, Symbol};

pub const PPDL_BACKEND_CPU: i32 = 0;
pub const PPDL_BACKEND_CUDA: i32 = 1;
pub const PPDL_IMG_SIZE: usize = 800;
pub const PPDL_NUM_DETS: usize = 300;
pub const PPDL_DET_FIELDS: usize = 7;
pub const PPDL_V4_DET_FIELDS: usize = 11;

/// Why the native CUDA backend can or cannot be used at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuState {
    Ready,
    /// `XDOC_PPDL_FORCE_CPU` is set.
    Forced,
    /// `nvcuda.dll` is missing or its driver cannot be initialised.
    NoDriver,
    /// A CUDA driver is present but reports no device.
    NoDevice,
    /// Driver and device are fine, but no NVRTC runtime is installed.
    NoNvrtc,
}

impl GpuState {
    pub fn is_ready(self) -> bool {
        self == GpuState::Ready
    }

    pub fn reason(self) -> &'static str {
        match self {
            GpuState::Ready => "CUDA ready",
            GpuState::Forced => "CPU forced by XDOC_PPDL_FORCE_CPU",
            GpuState::NoDriver => "no CUDA driver (nvcuda.dll)",
            GpuState::NoDevice => "no NVIDIA device",
            GpuState::NoNvrtc => "no NVRTC runtime (nvrtc64_*.dll)",
        }
    }
}

/// The kernels are compiled at runtime, so a CUDA driver alone is not enough:
/// without `nvrtc64_*.dll` the native backend cannot build its graph.
pub fn nvrtc_available() -> bool {
    // Newest first; cudarc loads the first one it finds on PATH.
    const NAMES: [&str; 12] = [
        "nvrtc64_130_0.dll",
        "nvrtc64_130_1.dll",
        "nvrtc64_129_0.dll",
        "nvrtc64_128_0.dll",
        "nvrtc64_127_0.dll",
        "nvrtc64_126_0.dll",
        "nvrtc64_125_0.dll",
        "nvrtc64_124_0.dll",
        "nvrtc64_123_0.dll",
        "nvrtc64_122_0.dll",
        "nvrtc64_121_0.dll",
        "nvrtc64_120_0.dll",
    ];
    NAMES.iter().any(|n| {
        // Also look next to the executable and in CUDA_PATH, which is where a
        // normal toolkit install puts it but the process PATH may not include.
        if unsafe { Library::new(n).is_ok() } {
            return true;
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Ok(cuda) = std::env::var("CUDA_PATH") {
            dirs.push(PathBuf::from(cuda).join("bin"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(d) = exe.parent() {
                dirs.push(d.join("ppdl"));
                dirs.push(d.to_path_buf());
            }
        }
        dirs.iter().any(|d| {
            let p = d.join(n);
            p.exists() && unsafe { Library::new(&p).is_ok() }
        })
    })
}

/// Full startup probe: driver + device + NVRTC.
pub fn gpu_probe() -> GpuState {
    if std::env::var("XDOC_PPDL_FORCE_CPU").is_ok() {
        return GpuState::Forced;
    }
    let has_device = unsafe {
        let lib = match Library::new("nvcuda.dll") {
            Ok(l) => l,
            Err(_) => return GpuState::NoDriver,
        };
        let init: Symbol<unsafe extern "C" fn(u32) -> i32> = match lib.get(b"cuInit\0") {
            Ok(s) => s,
            Err(_) => return GpuState::NoDriver,
        };
        if init(0) != 0 {
            return GpuState::NoDriver;
        }
        let count: Symbol<unsafe extern "C" fn(*mut i32) -> i32> =
            match lib.get(b"cuDeviceGetCount\0") {
                Ok(s) => s,
                Err(_) => return GpuState::NoDriver,
            };
        let mut n: i32 = 0;
        count(&mut n) == 0 && n > 0
    };
    if !has_device {
        return GpuState::NoDevice;
    }
    if !nvrtc_available() {
        return GpuState::NoNvrtc;
    }
    GpuState::Ready
}

/// Best-effort probe for a usable CUDA device, so the layout backend can be
/// picked before paying for a model load. `cuInit` is idempotent and cheap
/// (~10 ms warm), and a driver without devices simply reports zero.
pub fn cuda_available() -> bool {
    gpu_probe().is_ready()
}

/// `PP-DocLayoutV4-f32.gguf` -> `PP-DocLayoutV4.onnx` next to it, if present.
pub fn onnx_sibling(gguf: &Path) -> Option<PathBuf> {
    let dir = gguf.parent()?;
    let stem = gguf.file_stem()?.to_string_lossy().replace("-f32", "");
    let candidate = dir.join(format!("{stem}.onnx"));
    candidate.exists().then_some(candidate)
}

#[repr(C)]
pub struct PpdlResult {
    pub dets: *const f32,
    pub num_dets: i32,
    pub masks: *const i32,  // unused by xDoc
    pub infer_ms: f64,
    pub graph_ms: f64,
    pub version: i32,
    pub det_fields: i32,
    pub warp: *const f32,   // V4: [angle, confidence, shear, kx, ky]
}

#[derive(Clone, Debug)]
pub struct PpdlV4Box {
    pub cls_id: u32,
    pub score: f32,
    pub quad: [[f32; 2]; 4],
    pub read_order: u32,
}

pub struct PpdlV4Output {
    pub boxes: Vec<PpdlV4Box>,
    pub warp: [f32; 5],
    pub infer_ms: f64,
    pub graph_ms: f64,
}

type InitExFn = unsafe extern "C" fn(*const i8, i32, i32) -> *mut c_void;
type InferExFn = unsafe extern "C" fn(*mut c_void, *const f32, i32, i32, f32, *mut PpdlResult) -> i32;
type FreeFn = unsafe extern "C" fn(*mut c_void);

pub struct PpdlLib {
    // Never unloaded: `FreeLibrary` runs the ggml statics' teardown while other
    // DLLs may still hold references, which crashed on the CPU backend after a
    // multi-threaded inference. The DLL is loaded once per process anyway.
    _lib: std::mem::ManuallyDrop<Library>,
    init_ex: InitExFn,
    infer_ex: InferExFn,
    free: FreeFn,
}

pub struct PpdlContext(*mut c_void);

/// A loaded ppdoclayout_c instance: library handle + live model context.
/// Field order matters — `ctx` must drop (call `ppdl_free`) while the library
/// is still mapped, so it is declared before `lib`.
pub struct PpdlBackend {
    ctx: PpdlContext,
    lib: PpdlLib,
    pub using_cuda: bool,
    pub dll_path: PathBuf,
}

// The C API context is used behind a tokio Mutex (one inference at a time);
// the raw pointer itself is only moved between threads.
unsafe impl Send for PpdlContext {}
unsafe impl Send for PpdlLib {}
unsafe impl Sync for PpdlLib {}

/// Candidate directories for ppdoclayout_c.dll, best first.
fn ppdl_dll_candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            v.push(d.join("ppdl"));
            v.push(d.to_path_buf());
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    v.push(manifest.join("lib").join("ppdl"));
    v.push(manifest.join("lib"));
    v.push(manifest.join("..").join("lib").join("ppdl"));
    v.push(manifest.join("..").join("lib"));
    v
}

impl PpdlBackend {
    /// Load the DLL and create an inference context. Tries CUDA first and
    /// falls back to the CPU backend when no usable GPU is present.
    pub fn load_and_init(model_path: &Path) -> Result<Self, String> {
        let dll_path = ppdl_dll_candidates()
            .iter()
            .map(|d| d.join("ppdoclayout_c.dll"))
            .find(|p| p.exists())
            .ok_or_else(|| {
                "ppdoclayout_c.dll not found (expected in <exe>/ppdl, <exe> or lib/ppdl)".to_string()
            })?;

        // LOAD_WITH_ALTERED_SEARCH_PATH: dependent DLLs (ggml*.dll) resolve from
        // this DLL's own directory first, while system dirs and PATH (CUDA
        // runtime) remain searchable.
        let lib = {
            let oslib = unsafe {
                libloading::os::windows::Library::load_with_flags(
                    &dll_path,
                    LOAD_WITH_ALTERED_SEARCH_PATH,
                )
            }
            .map_err(|e| format!("加载 {} 失败: {e}", dll_path.display()))?;
            Library::from(oslib)
        };

        // SAFETY: symbols exist in the DLL we just loaded; fn pointers are
        // copied out of the borrow so they outlive it.
        let (init_ex, infer_ex, free) = unsafe {
            let f: Symbol<InitExFn> = lib.get(b"ppdl_init_ex\0").map_err(|e| e.to_string())?;
            let g: Symbol<InferExFn> = lib.get(b"ppdl_infer_ex\0").map_err(|e| e.to_string())?;
            let h: Symbol<FreeFn> = lib.get(b"ppdl_free\0").map_err(|e| e.to_string())?;
            (*f, *g, *h)
        };
        let lib = PpdlLib { _lib: std::mem::ManuallyDrop::new(lib), init_ex, infer_ex, free };

        let cpath = CString::new(model_path.to_string_lossy().as_bytes())
            .map_err(|_| "model path contains NUL".to_string())?;

        // SAFETY: valid model path; the C side prints failure details to stderr.
        let mut using_cuda = true;
        let mut ctx = if cuda_available() {
            unsafe { (lib.init_ex)(cpath.as_ptr(), PPDL_BACKEND_CUDA, 0) }
        } else {
            std::ptr::null_mut()
        };
        if ctx.is_null() {
            eprintln!("[ppdl] CUDA unavailable, falling back to CPU");
            using_cuda = false;
            ctx = unsafe { (lib.init_ex)(cpath.as_ptr(), PPDL_BACKEND_CPU, 0) };
        }
        if ctx.is_null() {
            return Err("ppdl_init 失败（CUDA 与 CPU 均失败，详见 stderr）".to_string());
        }

        Ok(Self { lib, ctx: PpdlContext(ctx), using_cuda, dll_path })
    }

    /// Run V3 inference on a /255 CHW 3x800x800 float32 tensor. Returns the raw
    /// 300x7 detection rows (cls, score, x1, y1, x2, y2, order) in original
    /// image pixel coordinates, plus native graph + postprocess time in ms.
    pub fn infer(&mut self, image_chw: &[f32], ori_h: i32, ori_w: i32) -> Result<(Vec<[f32; 7]>, f64), String> {
        let mut res = PpdlResult {
            dets: std::ptr::null(), num_dets: 0, masks: std::ptr::null(),
            infer_ms: 0.0, graph_ms: 0.0, version: 0, det_fields: 0, warp: std::ptr::null(),
        };
        // SAFETY: ctx from init_ex, buffers sized per the C API contract.
        let rc = unsafe { (self.lib.infer_ex)(self.ctx.0, image_chw.as_ptr(), ori_h, ori_w, 0.0, &mut res) };
        if rc != 0 {
            return Err(format!("ppdl_infer_ex 失败 (code {rc})"));
        }
        if res.version != 3 || res.det_fields != PPDL_DET_FIELDS as i32 {
            return Err(format!("V3 model expected, got v{} / {} fields", res.version, res.det_fields));
        }
        let n = (res.num_dets as usize).min(PPDL_NUM_DETS);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            // SAFETY: dets points to num_dets * 7 floats, valid until next infer.
            let row = unsafe { std::slice::from_raw_parts(res.dets.add(i * PPDL_DET_FIELDS), PPDL_DET_FIELDS) };
            out.push([row[0], row[1], row[2], row[3], row[4], row[5], row[6]]);
        }
        Ok((out, res.infer_ms))
    }

    /// Run V4 ggml inference. Returns quads in original image pixel coordinates,
    /// already sorted by reading order and filtered at `threshold`.
    pub fn infer_v4(&mut self, image_chw: &[f32], ori_h: i32, ori_w: i32,
                    threshold: f32) -> Result<PpdlV4Output, String> {
        let mut res = PpdlResult {
            dets: std::ptr::null(), num_dets: 0, masks: std::ptr::null(),
            infer_ms: 0.0, graph_ms: 0.0, version: 0, det_fields: 0, warp: std::ptr::null(),
        };
        let rc = unsafe {
            (self.lib.infer_ex)(self.ctx.0, image_chw.as_ptr(), ori_h, ori_w, threshold, &mut res)
        };
        if rc != 0 {
            return Err(format!("ppdl_infer_ex 失败 (code {rc})"));
        }
        if res.version != 4 || res.det_fields != PPDL_V4_DET_FIELDS as i32 {
            return Err(format!("V4 model expected, got v{} / {} fields", res.version, res.det_fields));
        }
        let n = (res.num_dets as usize).min(PPDL_NUM_DETS);
        let mut boxes = Vec::with_capacity(n);
        for i in 0..n {
            let row = unsafe {
                std::slice::from_raw_parts(res.dets.add(i * PPDL_V4_DET_FIELDS), PPDL_V4_DET_FIELDS)
            };
            boxes.push(PpdlV4Box {
                cls_id: row[0] as u32,
                score: row[1],
                quad: [
                    [row[2], row[3]], [row[4], row[5]],
                    [row[6], row[7]], [row[8], row[9]],
                ],
                read_order: row[10] as u32,
            });
        }
        let mut warp = [0.0f32; 5];
        if !res.warp.is_null() {
            warp.copy_from_slice(unsafe { std::slice::from_raw_parts(res.warp, 5) });
        }
        Ok(PpdlV4Output { boxes, warp, infer_ms: res.infer_ms, graph_ms: res.graph_ms })
    }
}

impl Drop for PpdlBackend {
    fn drop(&mut self) {
        // SAFETY: ctx was created by ppdl_init_ex and not yet freed.
        unsafe { (self.lib.free)(self.ctx.0) };
    }
}
