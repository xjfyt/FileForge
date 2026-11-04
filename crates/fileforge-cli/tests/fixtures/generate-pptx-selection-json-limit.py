"""Run from the repository root after generate-pptx-json-limit.py.
Add an empty second slide, proving selection occurs before CLI JSON serialization
but after the original large presentation has passed core parsing budgets.
"""
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

fixtures = Path(__file__).parent
with ZipFile(fixtures / "pptx-json-limit.pptx") as archive:
    parts = {name: archive.read(name) for name in archive.namelist()}
parts["[Content_Types].xml"] = parts["[Content_Types].xml"].replace(
    b"</Types>",
    b'<Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>',
)
parts["ppt/presentation.xml"] = parts["ppt/presentation.xml"].replace(
    b"</p:sldIdLst>", b'<p:sldId id="257" r:id="r2"/></p:sldIdLst>'
)
parts["ppt/_rels/presentation.xml.rels"] = parts["ppt/_rels/presentation.xml.rels"].replace(
    b"</Relationships>",
    b'<Relationship Id="r2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/></Relationships>',
)
slide = parts["ppt/slides/slide1.xml"]
start = slide.index(b"<p:sp>")
end = slide.rindex(b"</p:sp>") + len(b"</p:sp>")
parts["ppt/slides/slide2.xml"] = slide[:start] + slide[end:]
with ZipFile(fixtures / "pptx-selection-json-limit.pptx", "w", compression=ZIP_DEFLATED, compresslevel=1) as archive:
    for name, content in parts.items():
        archive.writestr(name, content)
