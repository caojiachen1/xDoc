//! Startup accelerator probe.
//!
//! The UI offers the CUDA layout backends only when the machine can actually
//! run them, and it needs to tell three cases apart: NVIDIA GPU with a working
//! driver, NVIDIA GPU whose toolkit (NVRTC) is missing, and everything else.
//! All probes are best effort — a failure reports "not available", never an
//! error — and the WMI query runs behind a hard timeout so startup cannot hang.

use serde::Serialize;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Serialize, Clone, Debug)]
pub struct AcceleratorInfo {
    /// Every display adapter Windows reports, e.g. "NVIDIA GeForce RTX 5080".
    pub gpu_names: Vec<String>,
    pub nvidia_gpu: bool,
    /// Driver present and at least one CUDA device enumerated.
    pub cuda: bool,
    /// NVRTC runtime DLL found (the native Rust backend compiles kernels at startup).
    pub nvrtc: bool,
    pub cuda_toolkit: Option<String>,
    pub cuda_download_url: String,
}

#[tauri::command]
pub async fn check_accelerator() -> AcceleratorInfo {
    tauri::async_runtime::spawn_blocking(probe)
        .await
        .unwrap_or_else(|_| probe_fallback())
}

fn probe() -> AcceleratorInfo {
    let gpu_names = gpu_names();
    let nvidia_gpu = gpu_names
        .iter()
        .any(|n| n.to_ascii_lowercase().contains("nvidia"));
    let info = AcceleratorInfo {
        gpu_names,
        nvidia_gpu,
        cuda: crate::ppdl_gpu::cuda_available(),
        nvrtc: nvrtc_status().0,
        cuda_toolkit: cuda_toolkit_dir(),
        cuda_download_url: "https://developer.nvidia.com/cuda-downloads".to_string(),
    };
    eprintln!(
        "[env] gpu={:?} nvidia={} cuda={} nvrtc={}",
        info.gpu_names, info.nvidia_gpu, info.cuda, info.nvrtc
    );
    info
}

fn probe_fallback() -> AcceleratorInfo {
    AcceleratorInfo {
        gpu_names: Vec::new(),
        nvidia_gpu: false,
        cuda: false,
        nvrtc: false,
        cuda_toolkit: None,
        cuda_download_url: "https://developer.nvidia.com/cuda-downloads".to_string(),
    }
}

fn cuda_toolkit_dir() -> Option<String> {
    std::env::var("CUDA_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty() && PathBuf::from(s).exists())
}

/// `Get-CimInstance Win32_VideoController` is the only vendor-agnostic way to
/// see whether the machine has an AMD/Intel adapter, an NVIDIA one, or none.
/// Spawned on a helper thread because the command has no native timeout.
#[cfg(target_os = "windows")]
fn gpu_names() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance -ClassName Win32_VideoController | Select-Object -ExpandProperty Name",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stderr(Stdio::null())
            .output();
        let text = out
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        let _ = tx.send(text);
    });

    match rx.recv_timeout(std::time::Duration::from_secs(6)) {
        Ok(text) => text
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(not(target_os = "windows"))]
fn gpu_names() -> Vec<String> {
    Vec::new()
}

/// Look for `nvrtc64_*.dll` under the toolkit first, then try the common
/// names directly (a driver-only install has none of them).
fn nvrtc_status() -> (bool, Option<PathBuf>) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(root) = cuda_toolkit_dir() {
        let root = PathBuf::from(root);
        dirs.push(root.join("bin").join("x64"));
        dirs.push(root.join("bin"));
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("nvrtc64_") && name.ends_with(".dll") {
                return (true, Some(entry.path()));
            }
        }
    }
    for name in [
        "nvrtc64_130_0.dll",
        "nvrtc64_120_0.dll",
        "nvrtc64_112_0.dll",
    ] {
        // Loading is enough: cudarc resolves the same DLL by name at startup.
        if unsafe { libloading::Library::new(name) }.is_ok() {
            return (true, Some(PathBuf::from(name)));
        }
    }
    (false, None)
}

#[cfg(test)]
mod tests {
    #[test]
    fn probe_reports_hardware() {
        let info = super::probe();
        eprintln!(
            "gpu={:?} nvidia={} cuda={} nvrtc={} toolkit={:?}",
            info.gpu_names, info.nvidia_gpu, info.cuda, info.nvrtc, info.cuda_toolkit
        );
        assert!(!info.cuda_download_url.is_empty());
    }
}
