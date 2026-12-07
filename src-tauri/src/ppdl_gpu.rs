//! Layout-engine types plus the CUDA capability probe that decides, before a
//! model load, whether the native engine can build its graph on the GPU.
//!
//! The kernels are compiled at runtime with NVRTC, so a driver alone is not
//! enough: without `nvrtc64_*.dll` the engine has no CUDA path and runs on the
//! CPU executor instead.

use std::path::PathBuf;

use libloading::{Library, Symbol};

pub const PPDL_IMG_SIZE: usize = 800;
pub const PPDL_NUM_DETS: usize = 300;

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

/// Best-effort probe for a usable CUDA device. `cuInit` is idempotent and cheap
/// (~10 ms warm), and a driver without devices simply reports zero.
pub fn cuda_available() -> bool {
    gpu_probe().is_ready()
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
