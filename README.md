# xDoc

Document layout analysis and OCR tool built with Tauri, React, and TypeScript.

## Features

- PDF and image document layout analysis: PP-DocLayoutV3 on GGML, PP-DocLayoutV4 on the native Rust engine (quads + D²RO reading order)
- Two layout engines, selected in Settings: "V3 · GGML" and "V4 · native Rust". CUDA vs the AVX-512 CPU executor is decided by the startup probe, not by a setting
- PP-DocLayoutV4 accepts GGUF, safetensors or the official ONNX export as its weight file; the loader sniffs the header, so all three go through the same native path (the model also downloads in one click from `cjc1887415157/ppdoclayout-ggml` on ModelScope)
- The native engine (`ppdoclayout-cuda`: NVRTC kernels + cuBLAS, no ggml) runs the V4 graph at about 1.5x the speed of the GGML backend; without a usable CUDA device it falls back to a hand-written AVX-512 CPU executor (~214 ms vs ~780 ms per 800x800 page on an 8-core Zen 5). `XDOC_PPDL_FORCE_CPU=1` forces the CPU path for testing
- Startup hardware check: the setup page reports the detected adapter and whether CUDA / NVRTC are usable. An NVIDIA GPU without a toolkit gets a link to the CUDA download page; a non-NVIDIA or CPU-only machine is told CUDA is unsupported, and OCR starts disabled
- OCR text recognition (PaddleOCR-VL 1.8, GLM-OCR, and other GGUF models)
- AI-powered text analysis via LLM APIs

## Development

### Prerequisites

- [Node.js](https://nodejs.org/) (v18+)
- [Rust](https://www.rust-lang.org/) (latest stable)
- [pnpm](https://pnpm.io/)

### Setup

```bash
pnpm install
```

### Run

```bash
pnpm tauri dev
```

### Build

```bash
pnpm tauri build
```

### Oracle

`examples/v4_oracle.rs` runs the PP-DocLayoutV4 reference implementation on ONNX Runtime and
prints detections as JSON, so the native engine can be diffed against it box by box:

```bash
cd src-tauri
cargo run --release --example v4_oracle --features ort_oracle -- ../model/PP-DocLayoutV4.onnx page.png
```

The feature is off by default; the app itself never links that code.