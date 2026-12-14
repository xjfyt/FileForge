"""Offline differential conversion of an operator-provided, private corpus."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, replace
import hashlib
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import platform
import re
import struct
import subprocess
import tempfile
import unicodedata
from xml.etree import ElementTree
from zipfile import BadZipFile, ZipFile


ROUTES = {
    "md": ("docx", "html", "json"),
    "txt": ("docx", "html"),
    "docx": ("md", "html", "txt"),
    "html": ("docx", "md", "txt"),
    "rtf": ("docx", "md", "html", "txt"),
    "pdf": ("docx",),
}
ALIASES = {"markdown": "md", "htm": "html"}
PANDOC_FORMAT = {"md": "markdown", "txt": "markdown"}
STRUCTURES = (
    "Header", "BulletList", "OrderedList", "DefinitionList", "Table", "Note",
    "Math", "Link", "Image", "CodeBlock", "BlockQuote", "Strong", "Emph",
)
REPORT_LIMIT = 16 * 1024 * 1024
ARTIFACT_LIMIT = 128 * 1024 * 1024
CODE = re.compile(r"[a-zA-Z0-9_]{1,100}\Z")


@dataclass(frozen=True)
class Sample:
    path: Path
    relative: Path
    id: str
    format: str
    sha256: str


@dataclass(frozen=True)
class Runner:
    fileforge: Path
    pandoc: Path
    root: Path
    timeout: float
    baseline_only: bool
    page_render: frozenset
    baseline_fileforge: Path | None = None

    def execute(self, executable, args, cwd):
        try:
            return subprocess.run(
                [executable, *args], cwd=cwd, stdin=subprocess.DEVNULL,
                capture_output=True, timeout=self.timeout, check=False,
            )
        except subprocess.TimeoutExpired as error:
            raise CheckError("timeout") from error
        except OSError as error:
            raise CheckError("worker_start_failed") from error

    def oracle(self, args, cwd):
        return self.execute(self.pandoc, ["--sandbox", *args], cwd)

    def forge(self, args, cwd):
        return self.execute(self.fileforge, [*args, "--json"], cwd)


class CheckError(Exception):
    """Carry a public reason code without exposing filenames or worker output."""


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def inventory(root):
    salt = os.urandom(32)
    samples = []
    for directory, subdirs, files in os.walk(root, followlinks=False):
        folder = Path(directory)
        subdirs[:] = [name for name in sorted(subdirs) if not is_link(folder / name)]
        for name in sorted(files):
            path = folder / name
            if is_link(path) or not path.is_file():
                continue
            relative = path.relative_to(root)
            extension = relative.suffix.lower().lstrip(".") or "unknown"
            format_name = ALIASES.get(extension, extension)
            if not CODE.fullmatch(format_name):
                format_name = "unknown"
            identifier = hashlib.blake2b(
                os.fsencode(relative), key=salt, digest_size=8,
            ).hexdigest()
            samples.append(Sample(path, relative, identifier, format_name, digest(path)))
    return samples


def is_link(path):
    return path.is_symlink() or getattr(path, "is_junction", lambda: False)()


def json_bytes(raw, reason):
    try:
        if len(raw) <= REPORT_LIMIT:
            value = json.loads(raw)
            if isinstance(value, dict):
                return value
    except (ValueError, UnicodeError, RecursionError):
        pass
    raise CheckError(reason)


def receipt(process):
    value = json_bytes(process.stdout, "invalid_receipt")
    if value.get("schema_version") != "1.0" or value.get("exit_code") != process.returncode:
        raise CheckError("inconsistent_receipt")
    return value


def diagnostic_codes(report):
    return sorted({
        item["code"] for field in ("warnings", "losses", "diagnostics")
        for item in report.get(field, []) if isinstance(item, dict)
        if isinstance(item.get("code"), str) and CODE.fullmatch(item["code"])
    })


def verified_output(report, root, suffix, filename=None):
    outputs = report.get("outputs")
    if not isinstance(outputs, list) or len(outputs) != 1 or not isinstance(outputs[0], dict):
        raise CheckError("unexpected_output_count")
    output = outputs[0]
    raw_path = output.get("path")
    if not isinstance(raw_path, str):
        raise CheckError("unsafe_output_path")
    path = Path(raw_path)
    if not path.is_absolute() or is_link(path) or is_link(path.parent):
        raise CheckError("unsafe_output_path")
    path = path.resolve()
    if (path.parent.parent != root or not path.is_file() or path.suffix != suffix
            or (filename and path.name != filename)):
        raise CheckError("unsafe_output_path")
    size = path.stat().st_size
    if size > ARTIFACT_LIMIT or size != output.get("size_bytes"):
        raise CheckError("unexpected_output_size")
    if digest(path) != output.get("sha256"):
        raise CheckError("output_sha256_mismatch")
    manifest = path.parent / "manifest.json"
    if (is_link(manifest) or not manifest.is_file() or manifest.stat().st_size > REPORT_LIMIT
            or json_bytes(manifest.read_bytes(), "invalid_manifest") != report):
        raise CheckError("manifest_mismatch")
    return path


def inspect_docx(path):
    try:
        with ZipFile(path) as package:
            names = package.namelist()
            if (len(names) != len(set(names)) or "[Content_Types].xml" not in names
                    or package.testzip() is not None):
                raise CheckError("invalid_docx_package")
            document = ElementTree.fromstring(package.read("word/document.xml"))
            if document.tag != "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}document":
                raise CheckError("invalid_docx_main_part")
            return sum(name.startswith("word/media/") and not name.endswith("/") for name in names)
    except (OSError, ValueError, KeyError, RuntimeError, BadZipFile, ElementTree.ParseError) as error:
        raise CheckError("invalid_docx_package") from error


def ast_metrics(ast):
    if not all(isinstance(ast.get(field), kind) for field, kind in (
        ("blocks", list), ("meta", dict), ("pandoc-api-version", list),
    )):
        raise CheckError("invalid_pandoc_ast")
    tags = Counter()
    words = []
    contents = [ast["blocks"]]
    while contents:
        item = contents.pop()
        if isinstance(item, list):
            contents.extend(reversed(item))
        elif isinstance(item, dict):
            tag = item.get("t")
            data = item.get("c")
            if tag in STRUCTURES:
                tags[tag] += 1
            if tag == "Str" and isinstance(data, str):
                words.append(data)
            elif tag in ("Code", "CodeBlock", "Math") and isinstance(data, list):
                words.append(data[-1])
            elif tag in ("RawBlock", "RawInline") and isinstance(data, list):
                tags[tag] += 1
            else:
                contents.append(data)
    return tags, normalize_text("".join(words))


def normalize_text(text):
    return "".join(char for char in unicodedata.normalize("NFC", text) if not char.isspace())


def output_metrics(runner, path, target, cwd):
    media = inspect_docx(path) if target == "docx" else None
    if target != "docx":
        text = path.read_text(encoding="utf-8")
        if target == "json":
            ast = json_bytes(text, "invalid_pandoc_ast")
            return ast, ast_metrics(ast), media
        if target == "html":
            parser = HTMLParser()
            parser.feed(text)
            parser.close()
    reader = PANDOC_FORMAT.get(target, target)
    rendered = runner.oracle(["-f", reader, "-t", "json", path], cwd)
    if rendered.returncode != 0:
        raise CheckError("artifact_oracle_parse_failed")
    ast = json_bytes(rendered.stdout, "invalid_artifact_ast")
    return ast, ast_metrics(ast), media


def compare(base, candidate):
    base_ast, (base_tags, base_text), base_media = base
    new_ast, (new_tags, new_text), new_media = candidate
    result = {
        "ast_equal": base_ast == new_ast,
        "text_equal": base_text == new_text,
        "text_lengths": [len(base_text), len(new_text)],
        "structure_delta": {
            tag: new_tags[tag] - base_tags[tag]
            for tag in sorted(base_tags.keys() | new_tags.keys()) if base_tags[tag] != new_tags[tag]
        },
    }
    if base_media is not None:
        result["embedded_media_counts"] = [base_media, new_media]
    return result


def reformat(runner, sample, target, scratch):
    result = {"sample": sample.id, "from": sample.format, "to": target}
    reader = PANDOC_FORMAT.get(sample.format, sample.format)
    writer = PANDOC_FORMAT.get(target, target)
    baseline = None
    try:
        base = scratch / f"oracle.{target}"
        if sample.format == "pdf":
            result["baseline_kind"] = "fileforge_pandoc_stored_text_bridge"
            jobs = scratch / "oracle-jobs"
            jobs.mkdir()
            process = runner.forge([
                "reformat", "--backend", "pandoc", "--engine-exe", runner.pandoc,
                "--from", "pdf", "--to", "docx", "--root", runner.root,
                "--output-dir", jobs, "--expect-sha256", sample.sha256,
                "--trusted-input", sample.relative,
            ], scratch)
            report = receipt(process)
            result["baseline_codes"] = diagnostic_codes(report)
            if process.returncode == 0:
                base = verified_output(report, jobs, ".docx", "document.docx")
        else:
            process = runner.oracle(["-f", reader, "-t", writer, sample.path, "-o", base], scratch)
        result["pandoc_exit"] = process.returncode
        if process.returncode == 0:
            if not base.is_file():
                raise CheckError("missing_baseline_artifact")
            baseline = output_metrics(runner, base, target, scratch)
            result["baseline"] = "valid"
        else:
            baseline = None
            result["baseline"] = "rejected"
    except (CheckError, UnicodeError) as error:
        baseline = None
        result["baseline"] = "invalid_output"
        result["baseline_reason"] = error.args[0] if isinstance(error, CheckError) else "invalid_utf8"
    if runner.baseline_only:
        return result

    jobs = scratch / "jobs"
    jobs.mkdir()
    try:
        process = runner.forge([
            "reformat", "--profile", "miwork-pandoc",
            "--from", sample.format, "--to", target, "--root", runner.root,
            "--output-dir", jobs, "--expect-sha256", sample.sha256, sample.relative,
        ], scratch)
        result["fileforge_exit"] = process.returncode
        report = receipt(process)
        result["codes"] = diagnostic_codes(report)
        if process.returncode != 0:
            if report.get("status") != "failed" or report.get("outputs") != []:
                raise CheckError("invalid_rejection_receipt")
            result["candidate"] = "rejected" if not any(jobs.iterdir()) else "unexpected_published_job"
            return result
        if (report.get("status") != "success" or report.get("engine") != "native"
                or report.get("profile") != "miwork-pandoc"):
            raise CheckError("unexpected_job_status")
        if report.get("input", {}).get("sha256") != sample.sha256 or report.get("output_format") != target:
            raise CheckError("source_or_target_mismatch")
        path = verified_output(report, jobs, f".{target}", f"document.{target}")
        candidate = output_metrics(runner, path, target, scratch)
        result["candidate"] = "valid"
        if baseline is not None:
            result["comparison"] = compare(baseline, candidate)
    except (CheckError, UnicodeError) as error:
        result["candidate"] = "verification_failed"
        result["reason"] = error.args[0] if isinstance(error, CheckError) else "invalid_utf8"
    return result


def control(runner, sample, scratch):
    result = {"sample": sample.id, "format": sample.format}
    args = ["--root", runner.root, sample.relative]
    try:
        process = runner.forge(["document", *args], scratch)
        report = receipt(process)
        result["document"] = report.get("status")
        result["document_codes"] = diagnostic_codes(report)
        if sample.format in runner.page_render:
            pptx = sample.format == "pptx"
            jobs = scratch / "render"
            jobs.mkdir()
            process = runner.forge([
                "render", "--backend", "deckcraft-native" if pptx else "hayro",
                "--to", "png", "--pages", "1", "--output-dir", jobs,
                "--expect-sha256", sample.sha256, *(["--original-slides", "--trusted-input"] if pptx else []),
                *args,
            ], scratch)
            report = receipt(process)
            result["page_one"] = report.get("status")
            result["page_one_codes"] = diagnostic_codes(report)
            if process.returncode == 0:
                path = verified_output(report, jobs, ".png")
                with path.open("rb") as artifact:
                    prefix = artifact.read(24)
                if (len(prefix) != 24 or prefix[:8] != b"\x89PNG\r\n\x1a\n"
                        or prefix[12:16] != b"IHDR" or not all(struct.unpack(">II", prefix[16:24]))):
                    raise CheckError("invalid_png_header")
    except CheckError as error:
        result["reason"] = error.args[0]
    return result


def run_sample(runner, sample):
    with tempfile.TemporaryDirectory(prefix="ff-pandoc-corpus-") as temporary:
        folder = Path(temporary).resolve()
        controls = control(runner, sample, folder)
        if runner.baseline_fileforge:
            previous = folder / "control-baseline"
            previous.mkdir()
            prior = control(replace(runner, fileforge=runner.baseline_fileforge), sample, previous)
            controls["baseline"] = {key: value for key, value in prior.items() if key not in ("sample", "format")}
        records = []
        for target in ROUTES.get(sample.format, []):
            job = folder / target
            job.mkdir()
            records.append(reformat(runner, sample, target, job))
    controls["source_unchanged"] = sample.path.is_file() and digest(sample.path) == sample.sha256
    return controls, records


def summarize(records):
    routes = {}
    for result in records:
        route = f'{result["from"]}->{result["to"]}'
        counts = routes.setdefault(route, Counter())
        counts[f'baseline_{result["baseline"]}'] += 1
        if "candidate" in result:
            counts[f'candidate_{result["candidate"]}'] += 1
        if compared := result.get("comparison"):
            counts["ast_equal" if compared["ast_equal"] else "ast_differs"] += 1
            counts["text_equal" if compared["text_equal"] else "text_differs"] += 1
            if compared["structure_delta"]:
                counts["structure_differs"] += 1
            if "embedded_media_counts" in compared and len(set(compared["embedded_media_counts"])) > 1:
                counts["media_differs"] += 1
    return routes


def assess(controls, records, baseline_only):
    technical_failures = sum(
        "reason" in item or "reason" in (item.get("baseline") or {})
        for item in controls
    )
    technical_failures += sum(
        item["baseline"] == "invalid_output"
        or item.get("candidate") in ("verification_failed", "unexpected_published_job")
        for item in records
    )
    if baseline_only or not records:
        return dict(technical_failure_cases=technical_failures, exact_ast_parity=None)
    baseline_cases = [row for row in records if row["baseline"] == "valid"]
    exact_ast_parity = (
        bool(baseline_cases) and not technical_failures
        and all(item.get("source_unchanged", False) for item in controls)
        and all(row.get("comparison", {}).get("ast_equal") is True for row in baseline_cases)
    )
    return dict(technical_failure_cases=technical_failures, exact_ast_parity=exact_ast_parity)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--corpus", type=lambda value: Path(value).resolve(), required=True)
    parser.add_argument("--fileforge", type=lambda value: Path(value).resolve(), required=True)
    parser.add_argument("--baseline-fileforge", type=lambda value: Path(value).resolve())
    parser.add_argument("--pandoc", type=lambda value: Path(value).resolve(), required=True)
    parser.add_argument("--report", type=lambda value: Path(value).resolve(), required=True)
    parser.add_argument("--timeout", type=float, default=35)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--baseline-only", action="store_true")
    args = parser.parse_args()
    if not args.corpus.is_dir() or not args.fileforge.is_file() or not args.pandoc.is_file():
        parser.error("the corpus directory and both executable files must exist")
    if args.baseline_fileforge and not args.baseline_fileforge.is_file():
        parser.error("--baseline-fileforge must identify an existing executable file")
    if args.report.is_relative_to(args.corpus) or args.report.exists() or not args.report.parent.is_dir():
        parser.error("the report must be a new path outside the corpus with an existing parent")
    if not (0 < args.jobs <= 16 and 0 < args.timeout <= 600):
        parser.error("--jobs must be 1–16 and --timeout must be greater than zero and at most 600")
    samples = inventory(args.corpus)
    if not samples:
        parser.error("the corpus contains no regular files")
    probe = Runner(args.fileforge, args.pandoc, args.corpus, args.timeout, args.baseline_only, frozenset())
    with tempfile.TemporaryDirectory(prefix="ff-pandoc-preflight-") as scratch:
        capabilities = json_bytes(probe.forge(["capabilities"], scratch).stdout, "invalid_capabilities")
    native = capabilities["rendering"]
    render = set()
    if native["native_pdf"]["available"]:
        render.add("pdf")
    if any(item["available"] and item["name"] == "deckcraft-native" for item in native["native_office"]):
        render.add("pptx")
    native_routes = capabilities["reformat"]["optional_routes"]
    if not args.baseline_only:
        advertised = {
            (route["from"], route["to"]) for route in native_routes
            if route["backend"] == "native" and route["available"]
        }
        needed = {
            (sample.format, target) for sample in samples for target in ROUTES.get(sample.format, ())
        }
        if missing := needed - advertised:
            parser.error("FileForge is missing native routes: "
                         + ", ".join(f"{source}->{target}" for source, target in sorted(missing)))
    runner = replace(probe, page_render=frozenset(render), baseline_fileforge=args.baseline_fileforge)
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        outcomes = list(pool.map(lambda sample: run_sample(runner, sample), samples))
    controls = [value for value, _ in outcomes]
    records = [item for _, conversions in outcomes for item in conversions]
    unchanged = all(item["source_unchanged"] for item in controls)
    assessment = assess(controls, records, args.baseline_only)
    report = {
        "system": platform.system(), "architecture": platform.machine(),
        "fileforge_binary_sha256": digest(args.fileforge), "pandoc_binary_sha256": digest(args.pandoc),
        "baseline_fileforge_binary_sha256": digest(args.baseline_fileforge) if args.baseline_fileforge else None,
        "source_counts": dict(sorted(Counter(sample.format for sample in samples).items())),
        "all_sources_unchanged": unchanged,
        "baseline_only": args.baseline_only, "page_controls_enabled": sorted(render),
        "assessment": assessment, "routes": summarize(records),
        "conversion_cases": records, "read_render_controls": controls,
    }
    with args.report.open("x", encoding="utf-8", newline="\n") as output:
        json.dump(report, output, indent=2, ensure_ascii=False)
        output.write("\n")
    print(json.dumps({key: report[key] for key in (
        "source_counts", "all_sources_unchanged", "page_controls_enabled", "assessment", "routes",
    )}, ensure_ascii=False, indent=2))
    return 0 if unchanged and not assessment["technical_failure_cases"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
