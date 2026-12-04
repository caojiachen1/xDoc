// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Isolated legacy engine process, kept for the oracle harness only.
    if args.iter().any(|a| a == "--grobid-worker") {
        std::process::exit(xdoc_lib::grobid_worker_main());
    }

    // Native engine CLI, used by the oracle harness and for headless checks.
    if args.first().map(String::as_str) == Some("--rust-parse") {
        let (Some(out), Some(pdf)) = (args.get(1), args.get(2)) else {
            eprintln!("usage: xdoc --rust-parse <out.json> <pdf>");
            std::process::exit(2);
        };
        match xdoc_lib::rust_parse_document_json(pdf) {
            Ok(json) => {
                if let Err(e) = std::fs::write(out, json) {
                    eprintln!("write {out}: {e}");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("native parse failed: {e}");
                std::process::exit(1);
            }
        }
        std::process::exit(0);
    }

    // Diagnostic dump for calibration: exactly what the layout heuristics see.
    if args.first().map(String::as_str) == Some("--dump-lines") {
        let (Some(out), Some(pdf)) = (args.get(1), args.get(2)) else {
            eprintln!("usage: xdoc --dump-lines <out.json> <pdf>");
            std::process::exit(2);
        };
        match xdoc_lib::rust_dump_lines_json(pdf) {
            Ok(json) => {
                if let Err(e) = std::fs::write(out, json) {
                    eprintln!("write {out}: {e}");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("line dump failed: {e}");
                std::process::exit(1);
            }
        }
        std::process::exit(0);
    }

    // Oracle baseline: JVM parse, output written to a file so JVM stdout logs
    // cannot corrupt the JSON stream.
    if args.first().map(String::as_str) == Some("--grobid-oracle") {
        let Some(out) = args.get(1) else {
            eprintln!("usage: xdoc --grobid-oracle <out.json> <pdf>...");
            std::process::exit(2);
        };
        let pdfs = &args[2..];
        if pdfs.is_empty() {
            eprintln!("usage: xdoc --grobid-oracle <out.json> <pdf>...");
            std::process::exit(2);
        }
        match xdoc_lib::grobid_oracle_documents_json(pdfs) {
            Ok(json) => {
                if let Err(e) = std::fs::write(out, json) {
                    eprintln!("write {out}: {e}");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("oracle parse failed: {e}");
                std::process::exit(1);
            }
        }
        std::process::exit(0);
    }

    xdoc_lib::run()
}
