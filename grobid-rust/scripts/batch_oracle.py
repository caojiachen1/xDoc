import argparse
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path


REPO = Path(r"D:\Codebase\xDoc\grobid-rust")
SIC = REPO / "oracle" / "work" / "sic"
UNIQUE = SIC / "unique.json"
WORK = SIC / "corpus"
ALTO_DIR = WORK / "alto"
JAVA_DIR = WORK / "java_full"
TMP_DIR = WORK / "tmp"
DIFF_DIR = WORK / "diffs"
LOG_DIR = WORK / "logs"
RESULTS = WORK / "results.jsonl"
SUMMARY = WORK / "summary.json"

GROBID_HOME = Path(
    r"D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home"
)
ASSETS = GROBID_HOME.parent
JAVA = ASSETS / "runtime" / "bin" / "java.exe"
JAR = ASSETS / "grobid-core-0.9.1-onejar.jar"
JAVA_CP = f"{REPO / 'oracle' / 'classes'};{REPO / 'oracle' / 'src'};{JAR}"
RUST = REPO / "target" / "release" / "rustgrobid.exe"
PDFALTO = GROBID_HOME / "pdfalto" / "win-64" / "pdfalto" / "pdfalto.exe"

PDFALTO_CWD = PDFALTO.parent
JAVA_TIMEOUT = 900
RUST_TIMEOUT = 600
PDFALTO_TIMEOUT = 300

_write_lock = threading.Lock()


def ensure_dirs():
    for path in (ALTO_DIR, JAVA_DIR, TMP_DIR, DIFF_DIR, LOG_DIR):
        path.mkdir(parents=True, exist_ok=True)


def valid_alto(path: Path) -> bool:
    try:
        return path.stat().st_size > 1024 and b"<alto" in path.read_bytes()[:4096].lower()
    except OSError:
        return False


def valid_java_tei(path: Path) -> bool:
    try:
        if path.stat().st_size < 1024:
            return False
        text = path.read_text(encoding="utf-8", errors="ignore")
        return "<TEI" in text[:4096] and "</TEI>" in text[-4096:]
    except OSError:
        return False


def run_command(cmd, cwd, timeout):
    started = time.monotonic()
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
        )
        elapsed = time.monotonic() - started
        return {
            "code": proc.returncode,
            "stdout": proc.stdout.decode("utf-8", "replace"),
            "stderr": proc.stderr.decode("utf-8", "replace"),
            "seconds": elapsed,
        }
    except subprocess.TimeoutExpired as exc:
        elapsed = time.monotonic() - started
        return {
            "code": -999,
            "stdout": (exc.stdout or b"").decode("utf-8", "replace"),
            "stderr": (exc.stderr or b"").decode("utf-8", "replace") + "\nTIMEOUT",
            "seconds": elapsed,
        }


def write_log(sha, text):
    with _write_lock:
        (LOG_DIR / f"{sha}.log").write_text(text, encoding="utf-8", errors="replace")


def process_one(entry, resume):
    sha = entry["sha256"]
    name = sha[:16]
    source_pdf = Path(entry["path"])
    tmp_pdf = TMP_DIR / f"{name}.pdf"
    alto = ALTO_DIR / f"{name}.alto.xml"
    java_tei = JAVA_DIR / f"{name}.tei.xml"

    result = {
        "sha256": sha,
        "name": name,
        "path": entry["path"],
        "aliases": entry["aliases"],
        "size": entry["size"],
        "status": "",
        "detail": "",
        "alto_bytes": 0,
        "tei_bytes": 0,
        "pdfalto_s": 0.0,
        "java_s": 0.0,
        "rust_s": 0.0,
        "diff_prefix": "",
    }

    if resume and not valid_alto(alto) and not valid_java_tei(java_tei):
        # Keep going: a resumed run still has to repair missing artifacts.
        pass

    try:
        if not valid_alto(alto):
            if not tmp_pdf.exists():
                shutil.copyfile(source_pdf, tmp_pdf)
            run = run_command(
                [str(PDFALTO), "-q", "-blocks", "-noImage", str(tmp_pdf), str(alto)],
                PDFALTO_CWD,
                PDFALTO_TIMEOUT,
            )
            result["pdfalto_s"] = run["seconds"]
            if run["code"] != 0 or not valid_alto(alto):
                result["status"] = "pdfalto_error"
                result["detail"] = run["stderr"][-1200:] or run["stdout"][-1200:]
                write_log(sha, json.dumps(result, ensure_ascii=False, indent=1) + "\n" + run["stderr"])
                return result
        result["alto_bytes"] = alto.stat().st_size

        if not valid_java_tei(java_tei):
            if not tmp_pdf.exists():
                shutil.copyfile(source_pdf, tmp_pdf)
            run = run_command(
                [
                    str(JAVA),
                    "-cp",
                    JAVA_CP,
                    "JavaOracle",
                    "-gH",
                    str(GROBID_HOME),
                    "-pdf",
                    str(tmp_pdf),
                    "-alto",
                    str(alto),
                    "-out",
                    str(java_tei),
                    "-mode",
                    "fullteitei",
                ],
                REPO,
                JAVA_TIMEOUT,
            )
            result["java_s"] = run["seconds"]
            if run["code"] != 0 or not valid_java_tei(java_tei):
                result["status"] = "java_error"
                result["detail"] = (run["stderr"] or run["stdout"])[-2000:]
                write_log(sha, json.dumps(result, ensure_ascii=False, indent=1) + "\n" + run["stderr"])
                return result
        result["tei_bytes"] = java_tei.stat().st_size

        rust = run_command(
            [
                str(RUST),
                "processfulltext",
                "--alto",
                str(alto),
                "--grobid-home",
                str(GROBID_HOME),
                "--compare",
                str(java_tei),
            ],
            REPO,
            RUST_TIMEOUT,
        )
        result["rust_s"] = rust["seconds"]
        line = ""
        for candidate in reversed(rust["stdout"].splitlines()):
            if candidate.startswith("tei:"):
                line = candidate
                break
        if rust["code"] != 0 or not line:
            result["status"] = "rust_error"
            result["detail"] = (rust["stderr"] or rust["stdout"] or line)[-2000:]
            write_log(sha, json.dumps(result, ensure_ascii=False, indent=1) + "\n" + rust["stderr"])
            return result
        if "equal=true" in line:
            result["status"] = "ok"
            if tmp_pdf.exists():
                tmp_pdf.unlink(missing_ok=True)
            return result

        result["status"] = "diff"
        diff_prefix = DIFF_DIR / name
        rust_diff = run_command(
            [
                str(RUST),
                "processfulltext",
                "--alto",
                str(alto),
                "--grobid-home",
                str(GROBID_HOME),
                "--compare",
                str(java_tei),
                "--diff",
                str(diff_prefix),
            ],
            REPO,
            RUST_TIMEOUT,
        )
        result["diff_prefix"] = str(diff_prefix)
        result["detail"] = line
        write_log(
            sha,
            json.dumps(result, ensure_ascii=False, indent=1)
            + "\n"
            + (rust_diff["stderr"] or rust_diff["stdout"])[-4000:],
        )
        return result
    except Exception as exc:  # noqa: BLE001
        result["status"] = "harness_error"
        result["detail"] = repr(exc)
        write_log(sha, json.dumps(result, ensure_ascii=False, indent=1))
        return result


def load_entries(limit, offset, size_order):
    entries = json.loads(UNIQUE.read_text(encoding="utf-8"))
    if size_order:
        entries.sort(key=lambda row: (-row["size"], row["path"].lower()))
    else:
        entries.sort(key=lambda row: row["path"].lower())
    return entries[offset : offset + limit if limit else None]


def load_done():
    done = {}
    if not RESULTS.exists():
        return done
    for line in RESULTS.read_text(encoding="utf-8", errors="replace").splitlines():
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        done[row["sha256"]] = row
    return done


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--path-order", action="store_true")
    args = parser.parse_args()

    ensure_dirs()
    entries = load_entries(args.limit, args.offset, not args.path_order)
    done = load_done() if args.resume else {}
    if done:
        entries = [
            entry
            for entry in entries
            if not (
                done.get(entry["sha256"], {}).get("status") == "ok"
                and valid_java_tei(JAVA_DIR / f"{entry['sha256'][:16]}.tei.xml")
            )
        ]
    total = len(entries)
    print(f"pending={total} workers={args.workers}", flush=True)

    started = time.monotonic()
    counts = Counter()
    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        futures = {
            pool.submit(process_one, entry, args.resume): entry for entry in entries
        }
        for index, future in enumerate(as_completed(futures), 1):
            result = future.result()
            counts[result["status"]] += 1
            with _write_lock:
                with RESULTS.open("a", encoding="utf-8") as fh:
                    fh.write(json.dumps(result, ensure_ascii=False) + "\n")
            elapsed = time.monotonic() - started
            rate = index / elapsed if elapsed else 0
            print(
                f"[{index}/{total}] {result['status']:12} {result['name']} "
                f"{result['size'] / 1024 / 1024:.1f}MB "
                f"java={result['java_s']:.1f}s rust={result['rust_s']:.1f}s "
                f"rate={rate:.2f}/s eta={(total - index) / rate / 60:.1f}min"
                if rate
                else f"[{index}/{total}] {result['status']} {result['name']}",
                flush=True,
            )

    summary = {
        "total_unique": len(json.loads(UNIQUE.read_text(encoding="utf-8"))),
        "tested_this_run": total,
        "counts": dict(counts),
        "elapsed_s": round(time.monotonic() - started, 1),
        "workers": args.workers,
        "results_jsonl": str(RESULTS),
    }
    SUMMARY.write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0 if counts.get("diff", 0) + counts.get("rust_error", 0) + counts.get("java_error", 0) + counts.get("pdfalto_error", 0) + counts.get("harness_error", 0) == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
