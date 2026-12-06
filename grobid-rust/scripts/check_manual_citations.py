#!/usr/bin/env python3
"""Run hand-checked citation expectations against the corrected profile."""
from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
ROOT = REPO.parent
RUST = REPO / "target" / "release" / "rustgrobid.exe"
GROBID_HOME = ROOT / "src-tauri" / "target" / "grobid_assets" / "grobid-0.9.1" / "grobid-home"
CASES = REPO / "tests" / "manual" / "citations.json"
OUT = REPO / "oracle" / "work" / "manual"


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    data = json.loads(CASES.read_text(encoding="utf-8"))
    failures = 0
    for case in data["cases"]:
        alto = REPO / case["alto"]
        tei = OUT / f"{case['name']}.tei.xml"
        command = [
            str(RUST),
            "processfulltext",
            "--alto",
            str(alto),
            "--grobid-home",
            str(GROBID_HOME),
            "--out",
            str(tei),
        ]
        run = subprocess.run(command, cwd=REPO, capture_output=True, text=True)
        if run.returncode != 0 or not tei.exists():
            print(f"FAIL {case['name']}: rust exit {run.returncode}: {run.stderr[-500:]}")
            failures += 1
            continue
        text = tei.read_text(encoding="utf-8")
        errors = []
        for pattern in case.get("required", []):
            if not re.search(pattern, text):
                errors.append(f"required pattern missing: {pattern}")
        for pattern in case.get("forbidden", []):
            if re.search(pattern, text):
                errors.append(f"forbidden pattern matched: {pattern}")
        unresolved = text.count('<ref type="bibr">')
        resolved = text.count('<ref type="bibr" target="#b')
        if unresolved > case.get("max_unresolved", 0):
            errors.append(f"unresolved refs: {unresolved} > {case['max_unresolved']}")
        if resolved < case.get("min_resolved", 0):
            errors.append(f"resolved refs: {resolved} < {case['min_resolved']}")
        if errors:
            print(f"FAIL {case['name']}: " + "; ".join(errors))
            failures += 1
        else:
            print(f"PASS {case['name']} (resolved={resolved}, unresolved={unresolved})")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
