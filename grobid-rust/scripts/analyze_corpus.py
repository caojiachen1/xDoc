import json
import re
from collections import Counter, defaultdict
from pathlib import Path

REPO = Path(r"D:\Codebase\xDoc\grobid-rust")
SIC = REPO / "oracle" / "work" / "sic"
WORK = SIC / "corpus"
RESULTS = WORK / "results.jsonl"
DIFF_DIR = WORK / "diffs"
REPORT = SIC / "report.md"
CSV = SIC / "failures.csv"
ALL_CSV = SIC / "all_paths.csv"

PATTERNS = []


def opening_tag_at(text, index):
    tail = text[index:]
    if tail.startswith("<") and not tail.startswith("</"):
        end = tail.find(">")
        if end >= 0:
            return tail[: end + 1], index
    position = text.rfind("<", 0, index)
    while position >= 0 and text.startswith("</", position):
        position = text.rfind("<", 0, position)
    if position < 0:
        return "", -1
    end = text.find(">", position)
    if end < 0:
        return "", -1
    return text[position : end + 1], position


def category_for_tag(tag):
    lower = tag.lower()
    match = re.match(r"<\s*([a-zA-Z0-9_:.-]+)", tag)
    if not match:
        return ""
    name = match.group(1).lower()
    if name == "ref":
        for kind in ("bibr", "figure", "table"):
            if f'type="{kind}"' in lower:
                return f"{kind}_reference"
        return "reference"
    if name == "idno":
        return "doi_idno" if 'type="doi"' in lower else "idno"
    if name in {"listorg", "org"} and "funding" in lower:
        return "funding_list"
    if name == "div" and "funding" in lower:
        return "funding_section"
    return {
        "funder": "header_funder",
        "country": "country_key",
        "affiliation": "author_affiliation",
        "orgname": "org_name",
        "address": "author_address",
        "addrline": "author_address",
        "postcode": "author_address",
        "settlement": "author_address",
        "email": "author_email",
        "persname": "author",
        "forename": "author",
        "surname": "author",
        "date": "date",
        "note": "note",
        "figdesc": "figure_caption",
        "p": "body_text",
        "head": "body_heading",
        "title": "title",
    }.get(name, name)


def latest_rows():
    rows = {}
    if not RESULTS.exists():
        return rows
    for line in RESULTS.read_text(encoding="utf-8", errors="replace").splitlines():
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        rows[row["sha256"]] = row
    return rows


def first_diff(a, b):
    limit = min(len(a), len(b))
    index = 0
    while index < limit and a[index] == b[index]:
        index += 1
    return index


def changed_bytes(a, b):
    a = a.rstrip()
    b = b.rstrip()
    prefix = first_diff(a, b)
    suffix = 0
    limit = min(len(a), len(b)) - prefix
    while suffix < limit and a[len(a) - 1 - suffix] == b[len(b) - 1 - suffix]:
        suffix += 1
    return (len(a) - prefix - suffix) + (len(b) - prefix - suffix), prefix, suffix


def classify(row):
    if row["status"] != "diff":
        return row["status"], "", 0
    prefix_path = Path(row.get("diff_prefix") or (DIFF_DIR / row["name"]))
    rust_path = prefix_path.with_suffix(prefix_path.suffix + ".rust")
    java_path = prefix_path.with_suffix(prefix_path.suffix + ".java")
    if not rust_path.exists() or not java_path.exists():
        return "diff_missing_files", "", -1
    rust = rust_path.read_text(encoding="utf-8", errors="replace")
    java = java_path.read_text(encoding="utf-8", errors="replace")
    index = first_diff(rust, java)
    delta, _, _ = changed_bytes(rust, java)
    window = rust[max(0, index - 260) : index + 420]
    header_end = rust.find("</teiHeader>")
    location = "header" if header_end >= 0 and index < header_end else "body"
    rust_tag, rust_start = opening_tag_at(rust, index)
    java_tag, java_start = opening_tag_at(java, index)
    if java_start == index and java_tag:
        tag = java_tag
    elif rust_start == index and rust_tag:
        tag = rust_tag
    elif rust_tag and java_tag and rust_tag != java_tag and rust_start != java_start:
        tag = rust_tag if rust_start > java_start else java_tag
    else:
        tag = rust_tag or java_tag
    category = category_for_tag(tag)
    if category:
        signature = re.sub(r"\d+", "#", window)
        signature = re.sub(r"\s+", " ", signature)
        return f"{location}:{category}", signature, delta
    signature = re.sub(r"\d+", "#", window)
    signature = re.sub(r"\s+", " ", signature)
    return f"{location}:other", signature, delta


def main():
    rows = latest_rows().values()
    statuses = Counter(row["status"] for row in rows)
    classified = []
    for row in sorted(rows, key=lambda value: value["path"].lower()):
        category, signature, delta = classify(row)
        classified.append((row, category, signature, delta))

    categories = Counter(category for _, category, _, _ in classified)
    examples = defaultdict(list)
    for row, category, signature, delta in classified:
        if len(examples[category]) < 3:
            examples[category].append((row["name"], row["path"], signature, delta))

    with CSV.open("w", encoding="utf-8", newline="") as fh:
        fh.write("status,category,name,size,path,signature\n")
        for row, category, signature, delta in classified:
            signature = signature.replace('"', '""')
            path = row["path"].replace('"', '""')
            fh.write(
                f'{row["status"]},"{category}","{row["name"]}",{row["size"]},"{path}","{signature}"\n'
            )

    summary = json.loads((SIC / "summary.json").read_text(encoding="utf-8"))
    unique = json.loads((SIC / "unique.json").read_text(encoding="utf-8"))
    lines = []
    lines.append("# Silicon-carbon corpus oracle report")
    lines.append("")
    lines.append(f"- PDF paths: {summary['pdf_paths']}")
    lines.append(f"- Unique documents by SHA-256: {summary['unique_sha256']}")
    lines.append(f"- Duplicate paths: {summary['duplicate_paths']}")
    lines.append(f"- Unique documents tested: {len(rows)} / {len(unique)}")
    lines.append(f"- Exact java-compat matches: {statuses.get('ok', 0)}")
    lines.append(
        f"- Exact match rate: {statuses.get('ok', 0) / max(1, len(rows)) * 100:.2f}%"
    )
    lines.append("- Comparator: normalized TEI equality (whitespace, generated IDs, application when, funder order).")
    lines.append(f"- Status counts: {dict(statuses)}")
    lines.append("")
    lines.append("## Failure categories")
    lines.append("")
    lines.append("| Category | Count |")
    lines.append("|---|---:|")
    for category, count in categories.most_common():
        lines.append(f"| {category} | {count} |")
    lines.append("")
    for category, count in categories.most_common(12):
        lines.append(f"### {category} ({count})")
        lines.append("")
        for name, path, signature, delta in examples[category]:
            lines.append(f"- `{name}` {path}")
            lines.append(f"  - `{signature[:260]}`")
        lines.append("")
    REPORT.write_text("\n".join(lines), encoding="utf-8")

    manifest = json.loads((SIC / "manifest.json").read_text(encoding="utf-8"))
    by_sha = {row["sha256"]: (category, delta) for row, category, _, delta in classified}
    status_by_sha = {row["sha256"]: row["status"] for row, _, _, _ in classified}
    path_status = Counter()
    with ALL_CSV.open("w", encoding="utf-8", newline="") as fh:
        fh.write("status,category,sha16,path\n")
        for entry in sorted(manifest, key=lambda value: value["path"].lower()):
            category, delta = by_sha.get(entry["sha256"], ("untested", -1))
            status = status_by_sha.get(entry["sha256"], "untested")
            path_status[status] += 1
            path = entry["path"].replace('"', '""')
            fh.write(
                f'{status},{category},{entry["sha256"][:16]},"{path}"\n'
            )
    print(json.dumps({"path_status": dict(path_status)}, ensure_ascii=False))
    with REPORT.open("a", encoding="utf-8") as fh:
        fh.write("\n## PDF path coverage\n\n")
        fh.write(f"- Total paths: {len(manifest)}\n")
        for status in ("ok", "diff", "rust_error", "java_error", "pdfalto_error", "untested"):
            fh.write(f"- {status}: {path_status.get(status, 0)}\n")
    print(json.dumps({"statuses": dict(statuses), "categories": dict(categories)}, ensure_ascii=False, indent=2))
    print(REPORT)


if __name__ == "__main__":
    main()
