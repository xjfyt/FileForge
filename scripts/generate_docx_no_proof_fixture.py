#!/usr/bin/env python3
"""Optional original public-API fixture, python-docx 1.2.0; no runtime dependency."""
from pathlib import Path
from docx import Document


def main():
    document = Document()
    document.add_paragraph("Stored text before proofing declarations")
    paragraph = document.add_paragraph()
    for text, value in [("雪\u00a0\u2028 code_identifier <&>", True), ("\tproofing enabled", False), ("", True)]:
        run = paragraph.add_run(text)
        run.font.no_proof = value
    table = document.add_table(rows=1, cols=2)
    for cell, value in zip(table.rows[0].cells, [True, False]):
        run = cell.paragraphs[0].add_run("cell text\nsecond line")
        run.font.no_proof = value
    document.add_paragraph("Stored text after proofing declarations")
    path = Path(__file__).resolve().parents[1] / "crates/fileforge-core/tests/fixtures/python-docx-no-proof.docx"
    document.save(path)


if __name__ == "__main__":
    main()
