#!/usr/bin/env python3
"""Offline black-box input and budget checks for a trusted local FileForge build."""

import argparse
import ctypes
from ctypes import wintypes
from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import runpy
import struct
import subprocess
import tempfile
import time
import zipfile


MIB = 1024 * 1024
REPORT_LIMIT = 32 * MIB
OFFICE_NS = "urn:oasis:names:tc:opendocument:xmlns"
CORPUS = Path(__file__).resolve().parents[1] / "tests" / "corpus" / "corpus.py"


def digest(data):
    return hashlib.sha256(data).hexdigest()


class WindowsMemory:
    """Read the OS-maintained high-water mark while retaining a process handle."""

    class Counters(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
            (name, ctypes.c_size_t)
            for name in (
                "peak_working_set",
                "working_set",
                "peak_paged_pool",
                "paged_pool",
                "peak_nonpaged_pool",
                "nonpaged_pool",
                "pagefile",
                "peak_pagefile",
            )
        ]

    def __init__(self):
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        psapi = ctypes.WinDLL("psapi", use_last_error=True)
        self.open = kernel32.OpenProcess
        self.open.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        self.open.restype = wintypes.HANDLE
        self.close = kernel32.CloseHandle
        self.close.argtypes = (wintypes.HANDLE,)
        self.close.restype = wintypes.BOOL
        self.query = psapi.GetProcessMemoryInfo
        self.query.argtypes = (
            wintypes.HANDLE,
            ctypes.POINTER(self.Counters),
            wintypes.DWORD,
        )
        self.query.restype = wintypes.BOOL

    def handle(self, pid):
        return self.open(0x0400 | 0x0010, False, pid)  # QUERY_INFORMATION | VM_READ

    def peak_bytes(self, handle):
        if not handle:
            return None
        counters = self.Counters()
        counters.cb = ctypes.sizeof(counters)
        if not self.query(handle, ctypes.byref(counters), counters.cb):
            return None
        return counters.peak_working_set or None


class Probe:
    def __init__(self, binary, root, cwd, timeout):
        self.binary, self.root, self.cwd, self.timeout = binary, root, cwd, timeout
        self.memory = WindowsMemory() if os.name == "nt" else None

    def run(self, case, args, check, input_bytes=None):
        result = {"case": case, "input_bytes": input_bytes}
        command = [str(self.binary), "--root", str(self.root), "--json", *args]
        started = time.monotonic()
        with subprocess.Popen(
            command, cwd=self.cwd, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ) as child:
            handle = self.memory.handle(child.pid) if self.memory else None
            try:
                try:
                    out, err = child.communicate(timeout=self.timeout)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.communicate()
                    return dict(result, outcome="fail", detail="subprocess timed out")
                peak = self.memory.peak_bytes(handle) if self.memory else None
            finally:
                if handle:
                    self.memory.close(handle)
        result.update(
            exit_code=child.returncode,
            wall_ms=round((time.monotonic() - started) * 1000, 1),
            peak_working_set_bytes=peak,
            stdout_bytes=len(out),
        )
        try:
            if err:
                raise ValueError(f"unexpected stderr ({len(err)} bytes)")
            if len(out) > REPORT_LIMIT:
                raise ValueError("stdout exceeds the maximum expected JSON report size")
            report = json.loads(out)
            if not isinstance(report, dict) or report.get("exit_code") != child.returncode:
                raise ValueError("JSON report and process exit disagree")
            detail = check(report)
        except (ValueError, TypeError, KeyError, IndexError) as error:
            return dict(result, outcome="fail", detail=str(error))
        return dict(result, outcome="pass", detail=detail)


def expect(condition, detail):
    if not condition:
        raise ValueError(detail)


def success(report):
    expect(report.get("exit_code") == 0 and report.get("status") == "success", "expected success")


def failure(code, diagnostic):
    def check(report):
        diagnostics = [item["code"] for item in report["diagnostics"]]
        expect(
            report["exit_code"] == code and diagnostic in diagnostics,
            f"expected exit {code} and {diagnostic}; got {report['exit_code']} and {diagnostics}",
        )
        expect(
            all(
                report.get(key) is None
                for key in ("table", "workbook", "document", "conversion", "content", "page")
            )
            and not report.get("outputs"),
            "rejection returned partial output",
        )
        return diagnostic
    return check


def odf(archive, flavor, body):
    media_type = f"application/vnd.oasis.opendocument.{flavor}"
    content = (
        f'<o:document-content xmlns:o="{OFFICE_NS}:office:1.0" '
        f'xmlns:t="{OFFICE_NS}:table:1.0" xmlns:x="{OFFICE_NS}:text:1.0">'
        f'<o:body><o:{flavor}>{body}</o:{flavor}></o:body></o:document-content>'
    )
    manifest = (
        f'<m:manifest xmlns:m="{OFFICE_NS}:manifest:1.0" m:version="1.2">'
        f'<m:file-entry m:full-path="/" m:media-type="{media_type}"/>'
        '<m:file-entry m:full-path="content.xml" m:media-type="text/xml"/>'
        "</m:manifest>"
    )
    return archive([
        ("mimetype", media_type),
        ("content.xml", content),
        ("META-INF/manifest.xml", manifest),
    ])


def pdf_with_pages(streams, declared_count=None):
    """Emit an exact classic xref so tests can distinguish page and tree failures."""
    count = len(streams)
    font = 3 + 2 * count
    kids = " ".join(f"{page} 0 R" for page in range(3, 3 + count))
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Count {declared_count or count} /Kids [{kids}] >>".encode(),
    ]
    for index in range(count):
        contents = 3 + count + index
        objects.append(
            f"<< /Type /Page /Parent 2 0 R /Contents {contents} 0 R "
            f"/Resources << /Font << /F1 {font} 0 R >> >> >>".encode()
        )
    for content, extra in streams:
        objects.append(
            f"<< /Length {len(content)} {extra} >>\nstream\n".encode()
            + content
            + b"\nendstream"
        )
    objects.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
    data = bytearray(b"%PDF-1.7\n")
    offsets = [0]
    for number, body in enumerate(objects, 1):
        offsets.append(len(data))
        data.extend(f"{number} 0 obj\n".encode() + body + b"\nendobj\n")
    xref = len(data)
    data.extend(f"xref\n0 {len(offsets)}\n0000000000 65535 f \n".encode())
    for offset in offsets[1:]:
        data.extend(f"{offset:010d} 00000 n \n".encode())
    data.extend(
        f"trailer\n<< /Size {len(offsets)} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    )
    return bytes(data)


def binary_cases():
    corpus = runpy.run_path(str(CORPUS))
    archive, xlsx = corpus["archive"], corpus["xlsx"]
    ordinary_zip = archive([("a.txt", "alpha"), ("b.txt", "beta")])
    local_mismatch = bytearray(ordinary_zip)
    local_mismatch[30:35] = b"c.txt"
    unicode_extra = io.BytesIO()
    with zipfile.ZipFile(unicode_extra, "w") as container:
        member = zipfile.ZipInfo("x.txt")
        member.extra = struct.pack("<HHB", 0x7075, 1, 1)
        container.writestr(member, "content")
    bomb = archive([("expansion.bin", bytes(4 * MIB))], compressed=True)
    sparse = archive(xlsx('<row r="1048576"><c r="XFD1048576"><v>42</v></c></row>'))
    def sheet(count):
        body = (
            '<t:table t:name="Sheet"><t:table-row>'
            f'<t:table-cell t:number-columns-repeated="{count}"><x:p>X</x:p></t:table-cell>'
            "<t:table-cell><x:p>TAIL</x:p></t:table-cell></t:table-row></t:table>"
        )
        return odf(archive, "spreadsheet", body)

    def exact_columns(report):
        if report["exit_code"] == 4:
            return failure(4, "security_rejected")(report)
        success(report)
        cells = report["document"]["sections"][0]["text"].split("\t")
        expect(cells == ["X"] * 1025 + ["TAIL"], f"repeated columns shifted TAIL: got {len(cells)} columns")
        return "1025 repeated cells and the following cell preserved"

    def csv_legacy(report):
        success(report)
        expect(report["table"]["rows"] == [["name", "value"], ["\u96ea", "7"]], "GBK/separator changed cells")
        return "exact GBK cells with explicit semicolon"

    def sparse_value(report):
        success(report)
        cell = report["workbook"]["sheets"][0]["cells"][0]
        expect(
            (cell["row"], cell["column"], cell["value"]["value"]) == (1048576, 16384, "42"),
            "sparse coordinate or value changed",
        )
        return "one stored cell at the maximum coordinate"

    def sparse_selection(report):
        success(report)
        artifact = report["conversion"]["content"].encode()
        expect(
            artifact == b'"42"\r\n' and report["output_sha256"] == digest(artifact),
            "selected one-cell CSV changed the stored value or digest",
        )
        return "one-cell rectangle converted"

    def partial_pdf(report):
        expect(
            report["exit_code"] == 5 and report["status"] == "partial"
            and report["pages"] == 3 and report["pdf_type"] == "undetermined"
            and report["pages_undecodable"] == [2]
            and report["pages_needing_ocr"] == [3]
            and report["page_diagnostics"][0]["page"] == 2
            and "GOOD_PAGE" in report["text"],
            "partial report lost text, page provenance, or failure classification",
        )
        return "readable, undecodable and empty pages remain distinct"

    def selected_pdf(report):
        success(report)
        expect(
            report["pages"] == 3 and report["pages_selected"] == [1, 3]
            and report["pdf_type"] == "undetermined"
            and report["pages_needing_ocr"] == [3]
            and [section["name"] for section in report["sections"]] == ["Page 1", "Page 3"]
            and "GOOD_PAGE" in report["text"],
            "selected report lost original page numbering or included the damaged page",
        )
        return "selected original pages skipped a damaged unselected content stream"

    # Eleven MiB of logical text from less than 250 KiB of XML. Nonempty
    # delimiters keep the amplification visible after whitespace normalization.
    paragraphs = ("<x:p>A" + '<x:s x:c="1024"/>' * 1024 + "B</x:p>") * 11
    budget = failure(4, "security_rejected")
    invalid_odf = failure(2, "invalid_odf")
    xlsx_csv = ["convert", "--format", "xlsx", "--to", "csv", "--sheet-index", "1"]
    cases = []

    def add(name, data, *args, check):
        cases.append((name, data, args, check))

    add("zip_duplicate_name", ordinary_zip.replace(b"b.txt", b"a.txt"), "inspect", check=budget)
    add("zip_local_directory_disagree", bytes(local_mismatch), "inspect", check=budget)
    add("zip_unicode_path_override", unicode_extra.getvalue(), "inspect", check=budget)
    add("zip_ratio_over_limit", bomb, "inspect", check=budget)
    add(
        "csv_gbk_semicolon", "name;value\n\u96ea;7\n".encode("gbk"),
        "extract", "--format", "csv", "--encoding", "gbk", "--delimiter", "semicolon",
        check=csv_legacy,
    )
    add(
        "csv_utf16_truncated_surrogate", b"\xff\xfeA\x00;\x00\x00\xd8",
        "extract", "--format", "csv", "--encoding", "utf-16le",
        check=failure(3, "unsupported_encoding"),
    )
    add(
        "csv_decoded_budget", b"\x80" * (8 * MIB // 3 + 1),
        "extract", "--format", "csv", "--encoding", "gbk", check=budget,
    )
    add(
        "odf_malformed_xml", odf(archive, "text", "<x:p>unclosed"),
        "extract", "--format", "odt", check=invalid_odf,
    )
    deep_paragraph = "<x:p>" + "<x:span>" * 130 + "text" + "</x:span>" * 130 + "</x:p>"
    add("odf_depth_limit", odf(archive, "text", deep_paragraph), "extract", "--format", "odt", check=budget)
    add("odf_repeat_expansion", odf(archive, "text", paragraphs), "extract", "--format", "odt", check=budget)
    add("ods_repeat_over_1024", sheet(1025), "extract", "--format", "ods", check=exact_columns)
    add("ods_repeat_invalid_zero", sheet(0), "extract", "--format", "ods", check=invalid_odf)
    add("xlsx_sparse_maximum", sparse, "extract", "--format", "xlsx", check=sparse_value)
    add("xlsx_sparse_unbounded_rectangle", sparse, *xlsx_csv, check=budget)
    add(
        "xlsx_sparse_selected_rectangle", sparse,
        *xlsx_csv, "--range", "XFD1048576", check=sparse_selection,
    )
    pages = [
        (b"BT /F1 12 Tf (GOOD_PAGE) Tj ET", ""),
        (b"unsupported content stream", "/Filter /JBIG2Decode"),
        (b"q Q", ""),
    ]
    mixed = pdf_with_pages(pages)
    add("pdf_strict_damaged_page", mixed, "extract", "--format", "pdf", check=failure(3, "unsupported_pdf"))
    add("pdf_partial_keeps_original_pages", mixed, "document", "--allow-partial-pdf-pages", check=partial_pdf)
    add("pdf_select_skips_unrequested_damage", mixed, "document", "--pages", "3,1", check=selected_pdf)
    add(
        "pdf_select_rejects_duplicate_pages", mixed, "extract", "--format", "pdf",
        "--pages", "1,1", check=failure(2, "invalid_pdf_page_selection"),
    )
    add(
        "pdf_partial_rejects_bad_tree", pdf_with_pages(pages, declared_count=4),
        "extract", "--format", "pdf", "--allow-partial-pdf-pages", check=failure(2, "invalid_pdf"),
    )
    return cases


def snapshot(directory):
    """Record content and entries without following links outside the fixture root."""
    entries = {}
    for current, dirs, names in os.walk(directory, followlinks=False):
        for name in [*dirs, *names]:
            path = Path(current) / name
            if path.is_symlink():
                state = ("symlink", os.readlink(path))
            elif path.is_dir():
                state = ("directory",)
            else:
                state = ("file", digest(path.read_bytes()))
            entries[path.relative_to(directory)] = state
    return entries


def run(binary, timeout, workers):
    with tempfile.TemporaryDirectory(prefix="fileforge-local-robustness-") as temp:
        parent = Path(temp).resolve()
        root, cwd = parent / "input", parent / "cwd"
        root.mkdir()
        cwd.mkdir()
        outside = parent / "outside.txt"
        outside.write_bytes(b"outside confinement sentinel")
        (root / "nested").mkdir()
        (root / "~$lock.docx").write_bytes(b"ignored lock fixture")
        text = b"".join(f"ROW{index:05}\n".encode() for index in range(2048))
        (root / "parallel.txt").write_bytes(text)
        link = root / "escape-link"
        skips = []
        try:
            link.symlink_to(outside)
        except OSError as error:
            if os.name != "nt" or error.winerror != 1314:
                raise
            skips.append({"case": "path_symlink_escape", "outcome": "skip", "detail": "Windows symlink privilege unavailable"})
        fixtures = binary_cases()
        for name, data, _, _ in fixtures:
            (root / (name + ".bin")).write_bytes(data)
        before = snapshot(parent)
        probe = Probe(binary, root, cwd, timeout)
        results = [
            probe.run(name, [args[0], name + ".bin", *args[1:]], check, len(data))
            for name, data, args, check in fixtures
        ]
        denied = failure(4, "security_rejected")
        for name, path in [
            ("path_parent_escape", "../outside.txt"),
            ("path_absolute_escape", str(outside)),
            ("path_directory", "nested"),
        ]:
            results.append(probe.run(name, ["inspect", path], denied))
        if link.is_symlink():
            results.append(probe.run("path_symlink_escape", ["inspect", link.name], denied))
        if os.name == "nt":
            for name, path in [("path_ntfs_stream", "parallel.txt:alternate"), ("path_windows_device", "NUL.txt")]:
                results.append(probe.run(name, ["inspect", path], denied))

        def ordered_batch(report):
            actual = [(item["input"]["path"], item["exit_code"]) for item in report["reports"]]
            expect(
                report["exit_code"] == 5 and report["status"] == "partial"
                and actual == [("parallel.txt", 0), ("missing", 1), ("parallel.txt", 0)]
                and report["skipped"] == [{"index": 3, "path": "~$lock.docx", "reason": "office_lock_sidecar"}],
                f"batch reordered results, changed failure classification, or lost skip: {actual}",
            )
            return "input order, duplicated input, missing file and lock skip preserved"

        results.append(probe.run(
            "batch_parallel_order",
            ["batch", "parallel.txt", "missing", "parallel.txt", "~$lock.docx", "--jobs", "4"],
            ordered_batch,
        ))

        def parallel_read(index):
            offset = index * 113
            expected = text[offset:offset + 64]

            def check(report):
                success(report)
                page = report["page"]
                expect(
                    page["start_byte"] == offset and page["text"].encode() == expected
                    and page["source_window_sha256"] == digest(expected),
                    "parallel window returned the wrong bytes or digest",
                )
                return "window bytes and SHA-256 agree"

            return probe.run(
                f"parallel_read_{index:02}",
                ["read-text", "parallel.txt", "--offset", str(offset), "--length", "64"],
                check,
                len(text),
            )

        with ThreadPoolExecutor(max_workers=workers) as pool:
            results.extend(pool.map(parallel_read, range(12)))
        results.extend(skips)
        unchanged = before == snapshot(parent)
        results.append({
            "case": "fixture_and_cwd_unchanged",
            "outcome": "pass" if unchanged else "fail",
            "detail": "snapshot compared fixture tree, outside sentinel and process working directory",
        })
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--report", type=Path, help="write a new JSON report; existing files are refused")
    parser.add_argument("--timeout", type=float, default=10, help="per subprocess, seconds")
    parser.add_argument("--workers", type=int, default=4, choices=range(1, 9))
    options = parser.parse_args()
    if not 0 < options.timeout <= 120:
        parser.error("--timeout must be in (0, 120]")
    binary = options.binary.resolve(strict=True)
    if not binary.is_file():
        parser.error("--binary must be an existing executable file")
    if options.report is not None and options.report.exists():
        parser.error("--report must name a new file")
    binary_sha256 = digest(binary.read_bytes())
    results = run(binary, options.timeout, options.workers)
    if digest(binary.read_bytes()) != binary_sha256:
        results.append({
            "case": "binary_changed",
            "outcome": "fail",
            "detail": "executable changed during the run; rebuild separately and retry",
        })
    report = {
        "platform": platform.platform(),
        "python": platform.python_version(),
        "binary_sha256": binary_sha256,
        "windows_peak_measurement": "GetProcessMemoryInfo.PeakWorkingSetSize" if os.name == "nt" else None,
        "workers": options.workers,
        "timeout_seconds": options.timeout,
        "results": results,
    }
    if options.report:
        with options.report.open("x", encoding="utf-8", newline="\n") as destination:
            json.dump(report, destination, ensure_ascii=False, indent=2)
            destination.write("\n")
    counts = {outcome: sum(row["outcome"] == outcome for row in results) for outcome in ("pass", "fail", "skip")}
    print(f"Local robustness: {counts['pass']} passed, {counts['fail']} failed, {counts['skip']} skipped")
    for row in results:
        if row["outcome"] != "pass":
            print(f"{row['outcome']}: {row['case']}: {row['detail']}")
    return int(counts["fail"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
