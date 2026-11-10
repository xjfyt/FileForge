#!/usr/bin/env python3
"""Read-only Markdown integrity checks; run from any directory with Python 3.10+.

This intentionally small parser supports ATX headings, inline/image links (including
balanced parentheses), and full/collapsed reference links. Code fences, inline code
and HTML comments are ignored. It is not a CommonMark validator or remote link
checker. Indented code blocks and escaped link markers are outside this subset;
use fenced code for Markdown examples. Keep EXPECTED_HEADINGS in sync with
deliberate document title changes.
"""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import sys
from urllib.parse import unquote, urlsplit

EXPECTED_HEADINGS = {
    "README.md": "FileForge",
    "docs/capabilities.md": "FileForge 能力总览与调用指南",
    "docs/architecture.md": "架构与报告契约",
    "docs/atomic-output.md": "Experimental atomic output publication",
    "docs/container-inspection.md": "ZIP / OOXML 有界检查",
    "docs/delimited-extraction.md": "Bounded CSV/TSV extraction",
    "docs/docx-extraction.md": "DOCX 已存储正文提取契约",
    "docs/format-matrix.md": "格式能力矩阵",
    "docs/html-conversion.md": "CSV/TSV → standalone HTML",
    "docs/milestone-acceptance.md": "原始 Milestone A–D 验收清单",
    "docs/pptx-extraction.md": "PPTX 幻灯片本地存储文本提取契约",
    "docs/risks.md": "风险与安全边界",
    "docs/roadmap.md": "路线图与原始 Milestone 验收",
    "docs/testing.md": "测试与验收指南",
    "docs/xlsx-extraction.md": "有界 XLSX 结构化提取",
    "docs/xlsx-table-conversion.md": "XLSX → CSV / TSV / HTML 表格转换",
}
SKIP_DIRS = {".git", "target", "__pycache__", ".venv", "node_modules"}
HEADING = re.compile(r"^ {0,3}#{1,6}\s+(.+?)(?:\s+#+)?\s*$", re.MULTILINE)
DEFINITION = re.compile(r'^ {0,3}\[([^]\n]+)\]:\s*(<[^>\n]+>|\S+)', re.MULTILINE)


def without_code(text: str) -> str:
    """Preserve newlines so diagnostics point to the original source line."""
    text = re.sub(r"<!--.*?-->", lambda m: re.sub(r"[^\n]", " ", m[0]), text, flags=re.S)
    result = []
    fence = None
    for line in text.splitlines(keepends=True):
        marker = re.match(r"^ {0,3}(`{3,}|~{3,})", line)
        if fence:
            if marker and marker[1][0] == fence[0] and len(marker[1]) >= len(fence):
                fence = None
            result.append("\n" if line.endswith("\n") else "")
        elif marker:
            fence = marker[1]
            result.append("\n" if line.endswith("\n") else "")
        else:
            result.append(line)
    # Mask inline code so example Markdown links are not treated as navigation.
    return re.sub(r"(`+)(.+?)\1", lambda m: re.sub(r"[^\n]", " ", m[0]), "".join(result))


def markdown_files(root: Path) -> list[Path]:
    paths = []
    for base, dirs, files in os.walk(root, followlinks=False):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS and not (Path(base) / d).is_symlink())
        paths.extend(Path(base) / f for f in sorted(files) if f.lower().endswith(".md") and not (Path(base) / f).is_symlink())
    return sorted(paths)


def links(text: str):
    """Yield (offset, destination) for supported Markdown links."""
    definitions = {m[1].casefold(): m[2].strip("<>") for m in DEFINITION.finditer(text)}
    for m in DEFINITION.finditer(text):
        yield m.start(), m[2].strip("<>")
    for m in re.finditer(r"!?\[[^]\n]*\]\(", text):
        start = m.end()
        if text[start:start + 1] == "<":
            end = text.find(">", start + 1)
            if end >= 0:
                yield m.start(), text[start + 1:end]
            continue
        depth, end = 0, start
        while end < len(text):
            char = text[end]
            if char == "\\" and end + 1 < len(text):
                end += 2
                continue
            if char == "(":
                depth += 1
            elif char == ")":
                if depth == 0:
                    break
                depth -= 1
            elif char.isspace() and depth == 0:
                break
            end += 1
        yield m.start(), text[start:end]
    for m in re.finditer(r"!?\[([^]\n]+)\]\[([^]\n]*)\]", text):
        label = (m[2] or m[1]).casefold()
        # Undefined reference links render as text, not actual links.
        if label in definitions:
            yield m.start(), definitions[label]


def anchors(text: str) -> set[str]:
    result = set()
    # Inline code belongs to the visible heading; strip delimiters before masking.
    clean = without_code(re.sub(r"(`+)(.+?)\1", r"\2", text))
    for m in HEADING.finditer(clean):
        title = re.sub(r"\[([^]]+)\]\([^)]*\)", r"\1", m[1])
        slug = re.sub(r"[^\w\- ]", "", title.lower()).replace(" ", "-")
        base, count = slug, 0
        while slug in result:
            count += 1
            slug = f"{base}-{count}"
        result.add(slug)
    result.update(re.findall(r'\b(?:id|name)=["\']([^"\']+)["\']', without_code(text)))
    return result


def check(root: Path, expected: dict[str, str] | None = None) -> tuple[list[str], int]:
    root = root.resolve()
    expected = EXPECTED_HEADINGS if expected is None else expected
    errors = []
    documents = {}
    for path in markdown_files(root):
        name = path.relative_to(root).as_posix()
        try:
            documents[name] = path.read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            errors.append(f"{name}: cannot read UTF-8 Markdown ({type(error).__name__})")
    for name, title in sorted(expected.items()):
        if name not in documents:
            errors.append(f"{name}: required document is missing or unreadable")
            continue
        headings = HEADING.search(without_code(documents[name]))
        actual = headings[1] if headings else "<missing>"
        if actual != title:
            errors.append(f"{name}: expected first heading {title!r}, found {actual!r}")
    bodies = {}
    for name, content in sorted(documents.items()):
        # Exclude only first heading and normalize whitespace, retaining code.
        body = re.sub(r"\s+", " ", HEADING.sub("", content, count=1)).strip()
        if len(body) >= 200:
            if body in bodies:
                errors.append(f"{name}: duplicate substantive body of {bodies[body]}")
            else:
                bodies[body] = name
        clean = without_code(content)
        for offset, destination in links(clean):
            destination = re.sub(r"\\([()])", r"\1", destination)
            try:
                url = urlsplit(destination)
            except ValueError:
                errors.append(f"{name}:{clean.count(chr(10), 0, offset) + 1}: malformed link {destination!r}")
                continue
            if url.scheme or url.netloc or not destination:
                continue
            label = f"{name}:{clean.count(chr(10), 0, offset) + 1}"
            decoded = unquote(url.path)
            target = ((root if decoded.startswith("/") else (root / name).parent) / decoded.lstrip("/")).resolve() if decoded else root / name
            if not target.is_relative_to(root):
                errors.append(f"{label}: local link escapes repository: {destination!r}")
                continue
            if not target.exists():
                errors.append(f"{label}: missing local link target: {destination!r}")
                continue
            target_name = target.relative_to(root).as_posix()
            if url.fragment and target_name in documents and unquote(url.fragment) not in anchors(documents[target_name]):
                errors.append(f"{label}: missing Markdown heading anchor: {destination!r}")
    return sorted(set(errors)), len(documents)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    errors, count = check(args.root)
    if errors:
        print("Documentation integrity FAILED:", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1
    print(f"Documentation integrity passed ({count} Markdown files checked).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
