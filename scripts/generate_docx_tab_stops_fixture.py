#!/usr/bin/env python3
"""Optional fixture regeneration with python-docx 1.2.0, never a runtime dependency.

ZIP timestamps are not stable. Tests compare stored content, not source ZIP bytes.
"""
from pathlib import Path
from docx import Document
from docx.shared import Inches
from docx.enum.text import WD_TAB_ALIGNMENT, WD_TAB_LEADER


def main():
    document = Document()
    paragraph = document.add_paragraph("Invoice\t123.45\t雪")
    tabs = paragraph.paragraph_format.tab_stops
    tabs.add_tab_stop(Inches(1))
    tabs.add_tab_stop(Inches(3), WD_TAB_ALIGNMENT.RIGHT, WD_TAB_LEADER.DOTS)
    table = document.add_table(rows=1, cols=1)
    paragraph = table.cell(0, 0).paragraphs[0]
    paragraph.text = "cell\tvalue"
    paragraph.paragraph_format.tab_stops.add_tab_stop(
        Inches(1), WD_TAB_ALIGNMENT.CENTER, WD_TAB_LEADER.DASHES
    )
    path = Path(__file__).resolve().parents[1] / "crates/fileforge-core/tests/fixtures/python-docx-tab-stops.docx"
    document.save(path)


if __name__ == "__main__":
    main()
