#!/usr/bin/env python3
"""Optional public-API fixture regeneration using python-docx 1.2.0.

No Python runtime/test dependency. ZIP timestamps are not promised stable.
"""
from pathlib import Path
from docx import Document
from docx.enum.section import WD_SECTION, WD_ORIENT
from docx.shared import Inches


def main():
    document = Document()
    document.sections[0].top_margin = -Inches(0.1)
    document.add_paragraph("Before\t雪\u00a0\u2028<&>")
    for name, start in [
        ("continuous", WD_SECTION.CONTINUOUS),
        ("column", WD_SECTION.NEW_COLUMN),
        ("page", WD_SECTION.NEW_PAGE),
        ("even", WD_SECTION.EVEN_PAGE),
        ("odd", WD_SECTION.ODD_PAGE),
    ]:
        section = document.add_section(start)
        section.orientation = WD_ORIENT.LANDSCAPE
        section.page_width = Inches(11)
        section.page_height = Inches(8.5)
        section.different_first_page_header_footer = True
        document.add_paragraph(name + " section text")
    document.add_table(rows=1, cols=1).cell(0, 0).text = "Table stays in body order"
    path = Path(__file__).resolve().parents[1] / "crates/fileforge-core/tests/fixtures/python-docx-sections.docx"
    document.save(path)


if __name__ == "__main__":
    main()
