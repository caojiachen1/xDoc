// Smoke test for the ppdl_ffi loading layer: loads ppdoclayout_c.dll from
// lib/ppdl, initializes the ggml backend, runs one inference on a raw tensor,
// and prints the top detections. Not part of the app.
//
//   cargo run --example ppdl_smoke -- <tensor.bin> <ori_h> <ori_w>
use xdoc_lib::ppdl_ffi::PpdlBackend;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (bin, ori_h, ori_w) = match args.len() {
        4 => (
            args[1].clone(),
            args[2].parse::<i32>().unwrap(),
            args[3].parse::<i32>().unwrap(),
        ),
        _ => (String::new(), 800, 800),
    };

    let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../model/PP-DocLayoutV3-f32.gguf");
    let mut backend = PpdlBackend::load_and_init(&model).expect("load_and_init failed");
    println!("using_cuda={}", backend.using_cuda);

    if bin.is_empty() {
        // zeros tensor: model still produces 300 rows
        let input = vec![0f32; 3 * 800 * 800];
        let (dets, infer_ms) = backend.infer(&input, ori_h, ori_w).expect("infer failed");
        println!("rows={} infer_ms={:.2}", dets.len(), infer_ms);
        return;
    }

    let raw = std::fs::read(&bin).expect("read tensor");
    let input: Vec<f32> = raw
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    assert_eq!(input.len(), 3 * 800 * 800);

    let (dets, infer_ms) = backend.infer(&input, ori_h, ori_w).expect("infer failed");
    let mut rows: Vec<&[f32; 7]> = dets.iter().filter(|r| r[1] >= 0.3).collect();
    println!("rows={} conf(>=0.3)={} infer_ms={:.2}", dets.len(), rows.len(), infer_ms);
    rows.sort_by(|a, b| b[1].total_cmp(&a[1]));
    for r in rows.iter().take(5) {
        println!("  cls={} score={:.3} box=({:.0},{:.0},{:.0},{:.0}) order={}",
            r[0] as u32, r[1], r[2], r[3], r[4], r[5], r[6] as u32);
    }
}
