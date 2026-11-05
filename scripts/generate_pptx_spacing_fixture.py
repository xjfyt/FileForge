#!/usr/bin/env python3
"""Regenerate the original paragraph-spacing fixture with python-pptx 1.0.2.

Only for fixture maintenance. Rust tests/runtime do not depend on python-pptx.
ZIP timestamps may change; tests compare parsed stored content, not ZIP bytes.
"""
from pathlib import Path
from pptx import Presentation
from pptx.util import Inches, Pt
from pptx.dml.color import RGBColor
from pptx.enum.text import PP_ALIGN, MSO_ANCHOR


def main():
    prs = Presentation()
    slide = prs.slides.add_slide(prs.slide_layouts[6])
    frame = slide.shapes.add_textbox(0, 0, Inches(5), Inches(2)).text_frame
    frame.word_wrap = True
    frame.vertical_anchor = MSO_ANCHOR.MIDDLE
    paragraph = frame.paragraphs[0]
    paragraph.alignment = PP_ALIGN.CENTER
    paragraph.level = 2
    paragraph.space_before = Pt(6)
    paragraph.space_after = Pt(9)
    paragraph.line_spacing = 1.5
    run = paragraph.add_run()
    run.text = "formatted text"
    font = run.font
    font.bold = font.italic = font.underline = True
    font.size = Pt(20)
    font.name = "Arial"
    font.color.rgb = RGBColor(1, 2, 3)
    target = Path(__file__).resolve().parents[1] / "crates/fileforge-core/tests/fixtures/python-pptx-paragraph-spacing.pptx"
    prs.save(target)


if __name__ == "__main__":
    main()
