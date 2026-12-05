import argparse
import json
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

REPO = Path(r"D:\Codebase\xDoc\grobid-rust")
SIC = REPO / "oracle" / "work" / "sic"
UNIQUE = SIC / "unique.json"
WORK = SIC / "corpus"
ALTO_DIR = WORK / "alto"
JAVA_DIR = WORK / "java_full"
TMP_DIR = WORK / "tmp"
SHARD_DIR = WORK / "shards"
LOG_DIR = WORK / "logs"
ALTO_ERRORS = WORK / "alto_errors.jsonl"

GROBID_HOME = Path(
    r"D:\Codebase\xDoc\src-tauri\target\grobid_assets\grobid-0.9.1\grobid-home"
)
ASSETS = GROBID_HOME.parent
JAVA = ASSETS / "runtime" / "bin" / "java.exe"
JAR = ASSETS / "grobid-core-0.9.1-onejar.jar"
JAVA_CP = f"{REPO / 'oracle' / 'classes'};{REPO / 'oracle' / 'src'};{JAR}"
PDFALTO = GROBID_HOME / "pdfalto" / "win-64" / "pdfalto" / "pdfalto.exe"


def ensure_dirs():
    for path in (ALTO_DIR, JAVA_DIR, TMP_DIR, SHARD_DIR, LOG_DIR):
        path.mkdir(parents=True, exist_ok=True)


def valid_alto(path):
    try:
        return path.stat().st_size > 1024 and b"<alto" in path.read_bytes()[:4096].lower()
    except OSError:
        return False


def valid_java(path):
    try:
        if path.stat().st_size < 1024:
            return False
        text = path.read_text(encoding="utf-8", errors="ignore")
        return "<TEI" in text[:4096] and "</TEI>" in text[-4096:]
    except OSError:
        return False


def make_alto(entry):
    name = entry["sha256"][:16]
    out = ALTO_DIR / f"{name}.alto.xml"
    if valid_alto(out):
        return {"name": name, "status": "cached"}
    tmp = TMP_DIR / f"{name}.pdf"
    try:
        shutil.copyfile(entry["path"], tmp)
        proc = subprocess.run(
            [str(PDFALTO), "-q", "-blocks", "-noImage", str(tmp), str(out)],
            cwd=str(PDFALTO.parent),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=300,
        )
        if proc.returncode != 0 or not valid_alto(out):
            return {
                "name": name,
                "status": "error",
                "detail": proc.stderr.decode("utf-8", "replace")[-1200:],
            }
        return {"name": name, "status": "ok"}
    except Exception as exc:  # noqa: BLE001
        return {"name": name, "status": "error", "detail": repr(exc)}
    finally:
        tmp.unlink(missing_ok=True)


def shard(entries, count):
    shards = [[] for _ in range(count)]
    for index, entry in enumerate(sorted(entries, key=lambda row: -row["size"])):
        shards[index % count].append(entry)
    return shards


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--alto-workers", type=int, default=12)
    parser.add_argument("--java-workers", type=int, default=12)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--skip-alto", action="store_true")
    parser.add_argument("--skip-java", action="store_true")
    args = parser.parse_args()

    ensure_dirs()
    entries = json.loads(UNIQUE.read_text(encoding="utf-8"))
    if args.limit:
        entries = entries[: args.limit]
    print(f"entries={len(entries)}", flush=True)

    if not args.skip_alto:
        started = time.monotonic()
        counts = {"ok": 0, "cached": 0, "error": 0}
        with ThreadPoolExecutor(max_workers=args.alto_workers) as pool:
            futures = [pool.submit(make_alto, entry) for entry in entries]
            for index, future in enumerate(as_completed(futures), 1):
                result = future.result()
                counts[result["status"]] += 1
                if result["status"] == "error":
                    with ALTO_ERRORS.open("a", encoding="utf-8") as fh:
                        fh.write(json.dumps(result, ensure_ascii=False) + "\n")
                if index % 50 == 0 or index == len(futures):
                    elapsed = time.monotonic() - started
                    rate = index / elapsed if elapsed else 0
                    print(
                        f"alto [{index}/{len(futures)}] {counts} rate={rate:.2f}/s "
                        f"eta={(len(futures) - index) / rate / 60:.1f}min"
                        if rate
                        else f"alto [{index}/{len(futures)}] {counts}",
                        flush=True,
                    )
        print(f"alto done {counts}", flush=True)

    pending = []
    for entry in entries:
        name = entry["sha256"][:16]
        alto = ALTO_DIR / f"{name}.alto.xml"
        out = JAVA_DIR / f"{name}.tei.xml"
        if valid_alto(alto) and not valid_java(out):
            pending.append(entry)
    print(f"java_pending={len(pending)}", flush=True)
    if args.skip_java or not pending:
        return 0

    shards = shard(pending, args.java_workers)
    processes = []
    started = time.monotonic()
    for index, shard_entries in enumerate(shards):
        if not shard_entries:
            continue
        manifest = SHARD_DIR / f"shard_{index:02}.tsv"
        with manifest.open("w", encoding="utf-8") as fh:
            for entry in shard_entries:
                name = entry["sha256"][:16]
                fh.write(
                    "\t".join(
                        [
                            name,
                            entry["path"],
                            str(ALTO_DIR / f"{name}.alto.xml"),
                            str(JAVA_DIR / f"{name}.tei.xml"),
                        ]
                    )
                    + "\n"
                )
        log = (LOG_DIR / f"java_shard_{index:02}.log").open("w", encoding="utf-8")
        process = subprocess.Popen(
            [
                str(JAVA),
                "-Xmx4g",
                "-cp",
                JAVA_CP,
                "BatchJavaOracle",
                "-gH",
                str(GROBID_HOME),
                "-manifest",
                str(manifest),
            ],
            cwd=str(REPO),
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        processes.append((index, process, log, len(shard_entries)))

    print(f"java_shards={len(processes)}", flush=True)
    for index, process, log, count in processes:
        process.wait()
        log.close()
        elapsed = time.monotonic() - started
        print(
            f"java shard {index:02} exit={process.returncode} docs={count} "
            f"elapsed={elapsed / 60:.1f}min",
            flush=True,
        )

    missing = []
    for entry in pending:
        name = entry["sha256"][:16]
        if not valid_java(JAVA_DIR / f"{name}.tei.xml"):
            missing.append(name)
    print(
        json.dumps(
            {
                "pending": len(pending),
                "missing": len(missing),
                "elapsed_min": round((time.monotonic() - started) / 60, 1),
                "missing_names": missing[:50],
            },
            ensure_ascii=False,
            indent=2,
        ),
        flush=True,
    )
    return 0 if not missing else 1


if __name__ == "__main__":
    sys.exit(main())
