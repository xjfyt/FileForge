"""Generate ordinary minimal stored-content samples; no adversarial ZIP/PDF cases.

Uses only Python's standard library. Deterministic ZIP timestamps and stored entries.
These are hand-authored OOXML subsets, not Office-renderer interoperability fixtures.
"""
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_STORED

HERE = Path(__file__).parent
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
REL = "http://schemas.openxmlformats.org/package/2006/relationships"
TYPES = "http://schemas.openxmlformats.org/package/2006/content-types"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
S = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
P = "http://schemas.openxmlformats.org/presentationml/2006/main"
A = "http://schemas.openxmlformats.org/drawingml/2006/main"


def relationships(items):
    return f'<Relationships xmlns="{REL}">' + "".join(
        f'<Relationship Id="{key}" Type="{R}/{kind}" Target="{target}"/>'
        for key, kind, target in items
    ) + "</Relationships>"


def package(name, main, kinds, parts):
    parts = {
        "[Content_Types].xml": f'<Types xmlns="{TYPES}">' + "".join(
            f'<Override PartName="/{path}" ContentType="application/vnd.openxmlformats-officedocument.{kind}+xml"/>'
            for path, kind in kinds
        ) + "</Types>",
        "_rels/.rels": relationships([("main", "officeDocument", main)]),
        **parts,
    }
    with ZipFile(HERE / name, "w") as archive:
        for path, xml in sorted(parts.items()):
            entry = ZipInfo(path, (2020, 1, 1, 0, 0, 0))
            entry.compress_type = ZIP_STORED
            archive.writestr(entry, xml.encode("utf-8"))


def main():
    package("ordinary.docx", "word/document.xml", [
        ("word/document.xml", "wordprocessingml.document.main")
    ], {
        "word/document.xml": f'<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>Hello stored document</w:t></w:r></w:p></w:body></w:document>'
    })
    package("ordinary.xlsx", "xl/workbook.xml", [
        ("xl/workbook.xml", "spreadsheetml.sheet.main"),
        ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet"),
    ], {
        "xl/workbook.xml": f'<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="Stored" sheetId="1" state="hidden" r:id="sheet"/></sheets></workbook>',
        "xl/_rels/workbook.xml.rels": relationships([("sheet", "worksheet", "worksheets/sheet1.xml")]),
        "xl/worksheets/sheet1.xml": f'<worksheet xmlns="{S}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Hello stored cell</t></is></c><c r="B1"><f>1+1</f><v>2</v></c></row></sheetData></worksheet>',
    })
    package("ordinary.pptx", "ppt/presentation.xml", [
        ("ppt/presentation.xml", "presentationml.presentation.main"),
        ("ppt/slides/slide1.xml", "presentationml.slide"),
    ], {
        "ppt/presentation.xml": f'<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="slide"/></p:sldIdLst></p:presentation>',
        "ppt/_rels/presentation.xml.rels": relationships([("slide", "slide", "slides/slide1.xml")]),
        "ppt/slides/slide1.xml": f'<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" show="0"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Hello stored slide</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>',
    })


if __name__ == "__main__":
    main()
