#!/usr/bin/env python3
"""Compare local PDF tools and check that FileForge's existing results are stable.

Only anonymized metrics go to stdout; input documents and extracted text stay local.
"""
import argparse
import collections
import hashlib
import json
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time


def run(exe, *args):
    start = time.perf_counter()
    try:
        result = subprocess.run([exe, *args], capture_output=True, timeout=30)
    except subprocess.TimeoutExpired:
        return "timeout", b"", 30_000.0
    return result.returncode, result.stdout, (time.perf_counter() - start) * 1000


def decode(raw):
    try:
        return json.loads(raw)
    except (ValueError, UnicodeError):
        return {}


def equivalent(report):
    return {k: v for k, v in report.items() if k not in {"job_id", "duration_ms"}}


def ff(exe, path, *args, use_json=True):
    return run(exe, "--root", path.parent, *(["--json"] if use_json else []), *args, path.name)


def timings(samples):
    return round(statistics.median(samples), 2)


def extract_pair(args, path):
    base_ms, current_ms, base_core, current_core, markdown_ms, table_ms = ([] for _ in range(6))
    for index in range(args.repeats):
        pair = [
            (args.baseline, base_ms, base_core),
            (args.fileforge, current_ms, current_core),
        ]
        reports = {}
        for exe, wall, core in (pair if index % 2 == 0 else reversed(pair)):
            status, raw, ms = ff(exe, path, "extract", "--format", "pdf")
            report = decode(raw)
            assert report and status == report["exit_code"] == 0
            wall.append(ms)
            core.append(report["duration_ms"])
            reports[exe] = report
        baseline, current = reports[args.baseline], reports[args.fileforge]
        assert equivalent(current) == equivalent(baseline), "default report changed"

        status, raw, ms = ff(args.fileforge, path, "extract", "--format", "pdf", "--pdf-tables")
        tables = decode(raw)
        assert status == tables["exit_code"] == 0
        table_ms.append(ms)
        tables = tables["document"]
        assert tables["pages"] == current["document"]["pages"]
        for table in tables["tables"]:
            occupied = set()
            for cell in table["cells"]:
                for row in range(cell["row"], cell["row"] + cell["row_span"]):
                    for col in range(cell["column"], cell["column"] + cell["column_span"]):
                        assert 1 <= row <= table["rows"] and 1 <= col <= table["columns"]
                        assert (row, col) not in occupied
                        occupied.add((row, col))
            assert len(occupied) == table["rows"] * table["columns"]

        status, raw, ms = ff(args.fileforge, path, "extract", "--format", "pdf", "--to", "md", use_json=False)
        assert status == 0
        markdown_ms.append(ms)
        content = raw.decode("utf-8")
        assert "\0" not in content
        # The first marker of each output section is a generated heading. Parse
        # fence state so an adversarial source heading cannot count as a page.
        pages, fence = [], None
        for line in content.splitlines():
            if re.fullmatch(r"\x60{3,}", line):
                if fence is None:
                    fence = line
                elif fence == line:
                    fence = None
            elif fence is None and (match := re.fullmatch(r"## Page (\d+)", line)):
                pages.append(int(match[1]))
        assert pages == [p["page"] for p in current["document"]["pages"]]

    return {
        "pages": current["document"]["page_count"],
        "ocr_pages": len(current["document"]["pages_needing_ocr"]),
        "unknown_glyphs": current["document"]["undecodable_codes"],
        "baseline_ms": timings(base_ms), "native_ms": timings(current_ms),
        "baseline_core_ms": timings(base_core), "native_core_ms": timings(current_core),
        "markdown_ms": timings(markdown_ms), "native_tables_ms": timings(table_ms),
        "native_tables": len(tables["tables"]),
        "table_pages_limited": tables.get("table_pages_limited", []),
    }, tables["tables"], current["document"]["pages"]


def alphanumeric(text):
    return "".join(char for char in text if char.isalnum())


def compare_tables(native, workbuddy):
    """Compare only pairs with unambiguous matching page and grid dimensions."""
    key = lambda t: (t["page"], t["rows"], t["columns"])
    left = collections.Counter(map(key, native))
    right = collections.Counter(map(key, workbuddy))
    pairs = {key(t): t for t in workbuddy if right[key(t)] == 1}
    metrics = collections.Counter()
    for table in native:
        if left[key(table)] != 1 or not (ref := pairs.get(key(table))):
            continue
        metrics["matched_dimensions"] += 1
        cells = {(c["row"] + 1, c["column"] + 1): c for c in ref["cells"]}
        for cell in table["cells"]:
            if not (ref_cell := cells.get((cell["row"], cell["column"]))):
                continue
            a, b = (re.sub(r"\s+", "", c["text"]) for c in (cell, ref_cell))
            metrics["aligned_cells"] += 1
            metrics["normalized_cells_equal"] += a == b
            metrics["alphanumeric_cells_equal"] += alphanumeric(a) == alphanumeric(b)
            metrics["spans_equal"] += all(cell[k] == ref_cell[k] for k in ("row_span", "column_span"))
            decimals = re.findall(r"\d+\.\d+", b)
            if decimals:
                metrics["decimal_cells"] += 1
                metrics["decimal_cells_equal"] += re.findall(r"\d+\.\d+", a) == decimals
    return dict(metrics)


def other_tools(args, path, folder, native_tables, native_pages, metrics):
    if args.workbuddy:
        for mode in ("md", "table"):
            status, raw, samples = None, b"", []
            for _ in range(args.repeats):
                with tempfile.TemporaryDirectory(dir=folder, prefix="workbuddy-") as temp:
                    tmp = Path(temp).resolve(strict=True)
                    if tmp.parent != folder:
                        raise ValueError("temporary tool output escaped the benchmark directory")
                    dest = tmp / ("text.md" if mode == "md" else "tables")
                    status, raw, ms = run(args.workbuddy, path, dest, "-f", mode, "--json")
                    samples.append(ms)
                    if status == 0 and mode == "table":
                        tables = [decode(f.read_bytes()) for f in sorted(dest.glob("*.json"))]
                        assert all(tables)
                        metrics["table_comparison"] = compare_tables(native_tables, tables)
                    if status == 0 and mode == "md":
                        parts = re.split(r"(?m)^<!-- Page (\d+) -->\s*$", dest.read_text(encoding="utf-8"))
                        pages = {int(n): text for n, text in zip(parts[1::2], parts[2::2])}
                        metrics["workbuddy_text_pages_matched"] = sum(
                            page["page"] in pages and alphanumeric(page["text"]) == alphanumeric(pages[page["page"]])
                            for page in native_pages
                        )
            report = decode(raw)
            metrics["workbuddy_" + mode] = {
                "exit": status, "ms": timings(samples), "counts": report.get("counts")
            }
    if args.pdftotext:
        samples = [run(args.pdftotext, "-enc", "UTF-8", "-layout", path, "-") for _ in range(args.repeats)]
        status, raw, _ = samples[-1]
        metrics["poppler"] = {"exit": status, "ms": timings([s[2] for s in samples]), "pages": raw.count(b"\x0c")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--fileforge", type=Path, required=True)
    parser.add_argument("--workbuddy", type=Path)
    parser.add_argument("--pdftotext", type=Path)
    parser.add_argument("--repeats", type=int, choices=range(1, 16), default=3)
    args = parser.parse_args()
    for attr in ("data", "baseline", "fileforge", "workbuddy", "pdftotext"):
        if path := getattr(args, attr):
            setattr(args, attr, path.resolve(strict=True))
    assert args.baseline != args.fileforge, "provide separate before and after binaries"
    files = [p for p in sorted(args.data.rglob("*")) if p.is_file()]
    before = {p: hashlib.sha256(p.read_bytes()).digest() for p in files}
    rows = []
    regression = collections.Counter()
    regression_statuses = collections.Counter()
    with tempfile.TemporaryDirectory(prefix="fileforge-pdf-bench-") as temp:
        folder = Path(temp).resolve(strict=True)
        if folder.parent != Path(tempfile.gettempdir()).resolve():
            raise ValueError("temporary benchmark directory is outside the system temp directory")
        for path in files:
            if path.suffix.lower() == ".pdf":
                metrics, tables, pages = extract_pair(args, path)
                other_tools(args, path, folder, tables, pages, metrics)
                rows.append({"sample": len(rows) + 1, "bytes": path.stat().st_size, **metrics})
            else:
                reports = [ff(exe, path, "document") for exe in (args.baseline, args.fileforge)]
                first, last = (decode(r[1]) for r in reports)
                assert first and last and equivalent(first) == equivalent(last)
                assert reports[0][0] == reports[1][0]
                regression[path.suffix.lower()] += 1
                regression_statuses[str(last["status"])] += 1
    assert before == {p: hashlib.sha256(p.read_bytes()).digest() for p in files}, "input changed"
    print(json.dumps({
        "repeats": args.repeats, "pdf": rows, "other_unchanged": dict(regression),
        "other_statuses": dict(regression_statuses), "source_hashes_unchanged": True,
        "baseline_sha256": hashlib.sha256(args.baseline.read_bytes()).hexdigest(),
        "fileforge_sha256": hashlib.sha256(args.fileforge.read_bytes()).hexdigest(),
    }, indent=2))


if __name__ == "__main__":
    main()
