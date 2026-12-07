// Smoke test for the native Rust backend: loads PP-DocLayoutV3 or V4 from any
// supported weight file, runs inference on a raw 3x800x800 /255 tensor and
// prints the top detections. Not part of the app.
//
//   cargo run --release --example ppdl_rust_smoke -- <weights> <tensor.bin> <ori_h> <ori_w>
use xdoc_lib::ppdl_rust::RustPpdl;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (model, bin, ori_h, ori_w) = match args.len() {
        5 => (
            std::path::PathBuf::from(&args[1]),
            args[2].clone(),
            args[3].parse::<i32>().unwrap(),
            args[4].parse::<i32>().unwrap(),
        ),
        _ => (
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../model/PP-DocLayoutV4-f32.gguf"),
            String::new(),
            800,
            800,
        ),
    };

    let t = std::time::Instant::now();
    let mut backend = RustPpdl::load_and_init(&model).expect("load_and_init failed");
    println!(
        "init {:.0} ms  revision v{}",
        t.elapsed().as_secs_f64() * 1000.0,
        backend.version()
    );

    let input: Vec<f32> = if bin.is_empty() {
        vec![0f32; 3 * 800 * 800]
    } else {
        let raw = std::fs::read(&bin).expect("read tensor");
        raw.chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    };
    assert_eq!(input.len(), 3 * 800 * 800);

    // First call captures the graph, later calls replay it.
    for i in 0..3 {
        let out = backend.infer_v4(&input, ori_h, ori_w, 0.02).expect("infer failed");
        let mut top: Vec<_> = out.boxes.iter().collect();
        top.sort_by(|a, b| b.score.total_cmp(&a.score));
        println!(
            "run {}: dets={} graph={:.2} ms total={:.2} ms warp=[{:.3} {:.3} {:.3} {:.3} {:.3}]",
            i, out.boxes.len(), out.graph_ms, out.infer_ms,
            out.warp[0], out.warp[1], out.warp[2], out.warp[3], out.warp[4]
        );
        if i == 2 {
            for b in top.iter().take(3) {
                let xs: Vec<f32> = b.quad.iter().map(|p| p[0]).collect();
                let ys: Vec<f32> = b.quad.iter().map(|p| p[1]).collect();
                println!(
                    "  cls={} score={:.4} x[{:.1},{:.1}] y[{:.1},{:.1}] order={}",
                    b.cls_id, b.score,
                    xs.iter().cloned().fold(f32::MAX, f32::min),
                    xs.iter().cloned().fold(f32::MIN, f32::max),
                    ys.iter().cloned().fold(f32::MAX, f32::min),
                    ys.iter().cloned().fold(f32::MIN, f32::max),
                    b.read_order
                );
            }
        }
    }

    // Cross-thread replay: the app creates the backend in one spawn_blocking
    // task and runs pages on whichever worker is free next.
    let input2 = input.clone();
    let moved = std::thread::spawn(move || {
        let out = backend
            .infer_v4(&input2, ori_h, ori_w, 0.02)
            .expect("cross-thread infer failed");
        (out.boxes.len(), out.graph_ms)
    })
    .join()
    .expect("worker panicked");
    println!("cross-thread: dets={} graph={:.2} ms", moved.0, moved.1);
}
