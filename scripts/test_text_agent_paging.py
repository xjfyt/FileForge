#!/usr/bin/env python3
"""Command-level pagination/cost regression checks. No third-party packages.

Run against a locally built CLI, e.g.:
  python3 scripts/test_text_agent_paging.py --binary target/release/fileforge
  python3 scripts/test_text_agent_paging.py --binary target/release/fileforge --full-size

Fixture sizes/result caps are reproducible examples, not universal tuning defaults.
Extreme --result-cap settings may exhaust the fixed test-workflow budgets; the
script then stops rather than silently raising them.
The script writes only disposable fixtures, never source or output artifacts.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time
from unittest.mock import patch


def check(condition, message="Regression check failed"):
    """Unlike assert, this check is retained by python -O."""
    if not condition:
        raise AssertionError(message)


class Runner:
    def __init__(self, binary, root, max_calls, max_read_bytes,
                 max_report_bytes=128 * 1024 * 1024):
        self.binary = binary
        self.root = root
        self.max_calls = max_calls
        self.max_read_bytes = max_read_bytes
        self.max_report_bytes = max_report_bytes
        self.calls = self.read_bytes = self.report_bytes = 0

    def call(self, args, request_read_cap):
        # Reserve the full request bound, not an old file size that may change.
        if self.calls >= self.max_calls:
            raise RuntimeError("aggregate call budget exhausted")
        if self.read_bytes + request_read_cap > self.max_read_bytes:
            raise RuntimeError("insufficient aggregate read budget for next request")
        report_cap = (8 if args[0] == "read-text" else 1) * 1024 * 1024
        if self.report_bytes + report_cap > self.max_report_bytes:
            raise RuntimeError("insufficient aggregate response budget for next request")
        self.calls += 1  # Failed calls count too.
        self.read_bytes += request_read_cap
        self.report_bytes += report_cap
        process = subprocess.run(
            [str(self.binary), "--root", str(self.root), "--json", *args],
            capture_output=True,
            check=False,
            timeout=30,
        )
        # Unknown/failed results keep the conservative reservation and stop.
        if process.returncode:
            raise RuntimeError(f"CLI failed with exit {process.returncode}")
        report = json.loads(process.stdout)
        actual = report["input"]["bytes_probed"]
        check(type(actual) is int and 0 <= actual <= request_read_cap,
              "Invalid source-read accounting in receipt")
        check(len(process.stdout) <= report_cap, "Response exceeded reserved cap")
        # Settle only after every receipt/accounting check passes.
        self.read_bytes -= request_read_cap - actual
        self.report_bytes -= report_cap - len(process.stdout)
        return report

    def summary(self):
        return {"calls": self.calls, "source_bytes_read": self.read_bytes,
                "report_bytes": self.report_bytes}


def overlapping_positions(data, literal):
    result, offset = [], 0
    while True:
        offset = data.find(literal, offset)
        if offset < 0:
            return result
        result.append(offset)
        offset += 1


def search_all(runner, name, data, literal, scan_bytes, result_cap):
    offset, hits, total_sum = 0, [], 0
    first = None
    while True:
        report = runner.call(
            ["search-text", name, "--literal", literal,
             "--offset", str(offset), "--scan-bytes", str(scan_bytes),
             "--max-results", str(result_cap)], scan_bytes + 3)
        found = report["search"]
        if first is None:
            first = {key: found[key] for key in (
                "end_of_file", "results_truncated", "next_offset",
                "first_omitted_match_start", "total_matches_in_scan")}
        hits.extend(hit["start_byte"] for hit in found["matches"])
        total_sum += found["total_matches_in_scan"]
        # EOF / next_offset=null does not imply that truncated hits were returned.
        next_offset = (found["first_omitted_match_start"]
                       if found["results_truncated"] else found["next_offset"])
        if next_offset is None:
            break
        check(next_offset > offset)
        offset = next_offset
    check(hits == overlapping_positions(data, literal.encode("utf-8")))
    return {"source_bytes": len(data), **runner.summary(),
            "matches": len(hits), "sum_of_scan_totals": total_sum,
            "first_response": first}



def failure_accounting_checks(binary, root):
    """Negative controls for both actual CLI failures and uncertain outcomes."""
    args = ["search-text", "bad.txt", "--literal", "a", "--scan-bytes", "64",
            "--max-results", "1"]
    (root / "bad.txt").write_bytes(b"a" * 32 + b"\xff")
    runner = Runner(binary, root, 1, 1024, 2 * 1024 * 1024)
    try:
        runner.call(args, 67)
    except RuntimeError:
        check(runner.calls == 1 and runner.read_bytes == 67)
        check(runner.report_bytes == 1024 * 1024)
    else:
        raise AssertionError("Late invalid input was not rejected")

    malformed = subprocess.CompletedProcess([], 0, b"not JSON", b"")
    invalid_count = subprocess.CompletedProcess(
        [], 0, json.dumps({"input": {"bytes_probed": 68}}).encode(), b"")
    oversized = subprocess.CompletedProcess(
        [], 0, json.dumps({"input": {"bytes_probed": 0}}).encode()
        + b" " * (1024 * 1024), b"")
    failure = subprocess.CompletedProcess([], 3, b"", b"")
    for outcome in (failure, malformed, invalid_count, oversized,
                    subprocess.TimeoutExpired("audit fixture", 1)):
        runner = Runner(binary, root, 1, 1024, 2 * 1024 * 1024)
        kwargs = ({"side_effect": outcome} if isinstance(outcome, Exception)
                  else {"return_value": outcome})
        with patch("subprocess.run", **kwargs) as mocked:
            try:
                runner.call(args, 67)
            except (RuntimeError, json.JSONDecodeError, AssertionError,
                    subprocess.TimeoutExpired):
                check(runner.calls == 1 and runner.read_bytes == 67)
                check(runner.report_bytes == 1024 * 1024)
            else:
                raise AssertionError("Invalid outcome unexpectedly succeeded")
            try:
                runner.call(args, 67)
            except RuntimeError:
                check(mocked.call_count == 1, "Budget failure launched another call")
            else:
                raise AssertionError("Failed call did not consume call budget")

    # A deliberately wrong hit must be caught by semantic checks, including -O.
    wrong = {"input": {"bytes_probed": 1}, "search": {
        "end_of_file": True, "results_truncated": False, "next_offset": None,
        "first_omitted_match_start": None, "total_matches_in_scan": 1,
        "matches": [{"start_byte": 1, "end_byte": 2}]}}
    fake = subprocess.CompletedProcess([], 0, json.dumps(wrong).encode(), b"")
    with patch("subprocess.run", return_value=fake):
        runner = Runner(binary, root, 1, 1024, 2 * 1024 * 1024)
        try:
            search_all(runner, "semantic-control.txt", b"a", "a", 4, 1)
        except AssertionError:
            pass
        else:
            raise AssertionError("Incorrect match escaped semantic validation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--full-size", action="store_true")
    parser.add_argument("--result-cap", type=int, default=1000)
    options = parser.parse_args()
    if not 4 <= options.result_cap <= 1000:
        parser.error("--result-cap must be 4..1000 for the no-truncation fixture")
    binary = options.binary.resolve(strict=True)
    result = {}
    with tempfile.TemporaryDirectory(prefix="fileforge-agent-paging-") as directory:
        root = Path(directory)
        dense = b"a" * (65536 if options.full_size else 4096)
        (root / "dense.txt").write_bytes(dense)
        for label, scan, cap in (
            ("dense_default", 4194304, 100),
            ("dense_more_results", 4194304, options.result_cap),
            # For m UTF-8 bytes and R>=4, W=m+R-1 permits at most R starts.
            ("dense_bounded_rescan", options.result_cap, options.result_cap),
        ):
            runner = Runner(binary, root, 10000, 64 * 1024 * 1024)
            start = time.monotonic()
            result[label] = search_all(runner, "dense.txt", dense, "a", scan, cap)
            result[label]["local_cli_wall_ms"] = round((time.monotonic() - start) * 1000, 3)
        first = result["dense_default"]["first_response"]
        check(first["end_of_file"] and first["next_offset"] is None)
        check(first["results_truncated"] and first["first_omitted_match_start"] == 100)
        check(result["dense_default"]["sum_of_scan_totals"] > len(dense))
        check(result["dense_bounded_rescan"]["source_bytes_read"] == len(dense))

        literal_size = 4096 if options.full_size else 256
        prefix = b"a" * (literal_size * 2)
        (root / "prefix.txt").write_bytes(prefix)
        literal = "a" * (literal_size - 1) + "b"
        for label, scan in (("long_literal_minimum", literal_size + 3),
                            ("long_literal_larger_window", 65536)):
            runner = Runner(binary, root, 10000, 64 * 1024 * 1024)
            result[label] = search_all(runner, "prefix.txt", prefix, literal, scan, 1000)
        check(result["long_literal_minimum"]["calls"] > 1)
        check(result["long_literal_minimum"]["source_bytes_read"] > len(prefix))
        check(result["long_literal_larger_window"]["calls"] == 1)

        unit = "line 雪😀\r\n".encode("utf-8")
        text = b"\xef\xbb\xbf" + unit * ((8 * 1024 * 1024 if options.full_size else 262144) // len(unit))
        (root / "pages.txt").write_bytes(text)
        for length in (4096, 65536, 1048576):
            runner = Runner(binary, root, 10000, 64 * 1024 * 1024)
            offset, digest = 0, hashlib.sha256()
            while True:
                page = runner.call(["read-text", "pages.txt", "--offset", str(offset),
                                    "--length", str(length)], length + 3)["page"]
                end = page["end_byte"]
                check(page["source_window_sha256"] == hashlib.sha256(text[offset:end]).hexdigest())
                digest.update(page["text"].encode("utf-8"))
                if page["next_offset"] is None:
                    break
                check(page["next_offset"] == end > offset)
                offset = end
            check(digest.digest() == hashlib.sha256(text[3:]).digest())
            result[f"read_length_{length}"] = {"source_bytes": len(text), **runner.summary()}

        # Aggregate limits reject before executing an additional request.
        for calls, byte_limit, report_limit in ((0, 1000, 8388608),
                                                (10, 3, 8388608),
                                                (10, 1000, 0)):
            runner = Runner(binary, root, calls, byte_limit, report_limit)
            try:
                runner.call(["read-text", "dense.txt", "--length", "4"], 7)
            except RuntimeError:
                check(runner.calls == runner.read_bytes == runner.report_bytes == 0)
            else:
                raise AssertionError("aggregate budget was not enforced")
        failure_accounting_checks(binary, root)
        result["budget_negative_controls"] = {"passed": True,
            "call_read_response_preflight": True, "failed_and_unknown_charged": True,
            "incorrect_semantics_rejected_under_optimization": True}
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
