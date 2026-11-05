#!/usr/bin/env python3
"""Optional original public-API fixture, python-pptx 1.0.2; no runtime dependency."""
from pathlib import Path
from pptx import Presentation
from pptx.util import Inches


def link(paragraph, text, target):
    run = paragraph.add_run()
    run.text = text
    run.hyperlink.address = target


def main():
    presentation = Presentation()
    slide = presentation.slides.add_slide(presentation.slide_layouts[6])
    paragraph = slide.shapes.add_textbox(0, 0, Inches(6), Inches(1)).text_frame.paragraphs[0]
    paragraph.text = "雪\u00a0\u2028 before "
    link(paragraph, "source <&>", "https://example.invalid/source?version=1&token=sample")
    paragraph.add_run().text = " after "
    link(paragraph, "", "https://example.invalid/empty")
    table = slide.shapes.add_table(1, 2, 0, Inches(2), Inches(6), Inches(1)).table
    table.cell(0, 0).text = "Contact"
    link(table.cell(0, 1).text_frame.paragraphs[0], "Email", "mailto:example@example.invalid")
    slide = presentation.slides.add_slide(presentation.slide_layouts[6])
    paragraph = slide.shapes.add_textbox(0, 0, Inches(6), Inches(1)).text_frame.paragraphs[0]
    link(paragraph, "Local file label", "file:///not-fetched/sample.txt")
    path = Path(__file__).resolve().parents[1] / "crates/fileforge-core/tests/fixtures/python-pptx-text-links.pptx"
    presentation.save(path)


if __name__ == "__main__":
    main()
